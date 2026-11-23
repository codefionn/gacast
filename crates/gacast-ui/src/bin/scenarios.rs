//! Renders every gacast screen headless: one PNG and one a11y JSON dump per
//! scenario, with `--check` running the scenario's assertions.
//!
//! ```text
//! gacast-ui-scenarios --list
//! gacast-ui-scenarios --scenario home-spaces --out home.png --dump-a11y home.json --check
//! gacast-ui-scenarios --all --out-dir shots --check
//! gacast-ui-scenarios --scenario login --window
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use gacast_ui::Language;
use gacast_ui::LayoutId;
use gacast_ui::scenario::{Scenario, build_with, check};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::scene::Point;
use strum::IntoEnumIterator;

#[derive(Parser, Debug)]
#[command(name = "gacast-ui-scenarios", about = "Render gacast screens headless")]
struct Cli {
    /// Scenario to render.
    #[arg(long, value_enum)]
    scenario: Option<Scenario>,
    /// PNG path for --scenario. Defaults to `<name>.png`.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Also write the accessibility tree as JSON (single scenario).
    #[arg(long)]
    dump_a11y: Option<PathBuf>,
    /// Print scenario names, one per line.
    #[arg(long)]
    list: bool,
    /// Render every scenario into --out-dir as `<name>.png` and `<name>.json`.
    #[arg(long)]
    all: bool,
    #[arg(long, default_value = ".")]
    out_dir: PathBuf,
    /// Run the scenario's assertions. Exits nonzero when one fails.
    #[arg(long)]
    check: bool,
    /// Skip writing the PNG (assertions and dump only, no GPU needed).
    #[arg(long)]
    no_png: bool,
    /// Window width. Defaults to the scenario's own, 1100 for most.
    #[arg(long)]
    width: Option<u32>,
    /// Window height. Defaults to the scenario's own, 700 for all.
    #[arg(long)]
    height: Option<u32>,
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// The language of the window: `en` or `de`.
    #[arg(long, default_value = "en", value_parser = parse_locale)]
    locale: Language,
    /// The layout of the window: `system`, `light`, `dark`, `high-contrast`, `compact`, `large`
    /// or `night`. Without it the scenario keeps the layout it ends in.
    #[arg(long, value_parser = parse_layout)]
    layout: Option<LayoutId>,
    /// Rest the pointer at `x,y` (logical pixels) before the shot, so the PNG shows the hover
    /// state of what is under it.
    #[arg(long, value_parser = parse_point)]
    hover: Option<(f32, f32)>,
    /// Act on the window before the shot, in the order given. Repeat it to click through a
    /// flow. Each step is one of `click:x,y` (press and release at logical pixels),
    /// `press:Name` (click the control with that accessible name, as a screen reader does),
    /// `type:Name=text` (set a text field's value), `wheel:x,y,dy` (turn the wheel over a
    /// point), `key:Name` (Enter, Escape, Tab, ShiftTab, Up, Down, Left, Right, Space,
    /// PageUp, PageDown) or `hover:x,y`. They run before --tab and --hover.
    #[arg(long, value_parser = parse_step)]
    step: Vec<Step>,
    /// Press Tab this many times before the shot, so the PNG shows the keyboard focus ring.
    #[arg(long, default_value_t = 0)]
    tab: u32,
    /// Switch to this layout after the first frame, as the Appearance list does, so the PNG
    /// shows what a running window looks like after the switch.
    #[arg(long, value_parser = parse_layout)]
    switch_to: Option<LayoutId>,
    /// Open the scenario in a real window instead of writing a PNG.
    #[arg(long)]
    window: bool,
}

/// `en` or `de`. The scenarios have no system language to follow.
fn parse_locale(value: &str) -> Result<Language, String> {
    match Language::from_code(value) {
        Some(language @ (Language::En | Language::De)) => Ok(language),
        _ => Err(format!("{value:?} is not a language: use en or de")),
    }
}

/// `x,y` in logical pixels.
fn parse_point(value: &str) -> Result<(f32, f32), String> {
    let parsed = value
        .split_once(',')
        .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
    parsed.ok_or_else(|| format!("{value:?} is not a point: use x,y"))
}

/// A built-in layout's id.
/// One action of --step.
#[derive(Clone, Debug)]
enum Step {
    Click(f32, f32),
    Press(String),
    Type(String, String),
    Wheel(f32, f32, f32),
    Key(String),
    Hover(f32, f32),
}

fn numbers(value: &str, count: usize) -> Result<Vec<f32>, String> {
    let parts: Vec<f32> = value
        .split(',')
        .map(|part| {
            part.trim()
                .parse::<f32>()
                .map_err(|e| format!("{value:?}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    if parts.len() == count {
        Ok(parts)
    } else {
        Err(format!("expected {count} numbers, got {value:?}"))
    }
}

fn parse_step(value: &str) -> Result<Step, String> {
    let (kind, rest) = value
        .split_once(':')
        .ok_or_else(|| format!("expected kind:args, got {value:?}"))?;
    match kind {
        "click" => numbers(rest, 2).map(|n| Step::Click(n[0], n[1])),
        "hover" => numbers(rest, 2).map(|n| Step::Hover(n[0], n[1])),
        "wheel" => numbers(rest, 3).map(|n| Step::Wheel(n[0], n[1], n[2])),
        "press" => Ok(Step::Press(rest.to_owned())),
        "key" => Ok(Step::Key(rest.to_owned())),
        "type" => rest
            .split_once('=')
            .map(|(name, text)| Step::Type(name.to_owned(), text.to_owned()))
            .ok_or_else(|| format!("expected type:Name=text, got {value:?}")),
        _ => Err(format!("unknown step kind {kind:?}")),
    }
}

/// The roles `press:Name` looks through, in order.
const PRESSABLE: [Role; 14] = [
    Role::MenuItem,
    Role::ComboBox,
    Role::ListBoxOption,
    Role::PasswordInput,
    Role::Button,
    Role::Link,
    Role::CheckBox,
    Role::Switch,
    Role::Radio,
    Role::Tab,
    Role::ListItem,
    Role::TextInput,
    Role::Slider,
    Role::Group,
];

fn run_step(built: &mut gacast_ui::scenario::Built, step: &Step) -> Result<(), String> {
    let app = &mut built.app;
    match step {
        Step::Click(x, y) => {
            let point = Point { x: *x, y: *y };
            let id = app
                .hit_test(point)
                .ok_or_else(|| format!("nothing to click at {x},{y}"))?;
            app.update_pointer_proximity(point);
            app.pointer_focus(Some(id));
            app.dispatch_click(id);
        }
        Step::Hover(x, y) => {
            app.update_pointer_proximity(Point { x: *x, y: *y });
        }
        Step::Press(name) => {
            let role = PRESSABLE
                .into_iter()
                .find(|role| app.find_widget(*role, Some(name)).is_some())
                .ok_or_else(|| format!("no control named {name:?}"))?;
            return gacast_ui::scenario::click(&built.ui, app, role, name);
        }
        Step::Type(name, text) => {
            let id = [
                Role::TextInput,
                Role::PasswordInput,
                Role::MultilineTextInput,
            ]
            .into_iter()
            .find_map(|role| app.find_widget(role, Some(name)))
            .ok_or_else(|| format!("no text field named {name:?}"))?;
            app.pointer_focus(Some(id));
            app.set_text_value(id, text);
        }
        Step::Wheel(x, y, dy) => {
            app.dispatch_wheel_at(Point { x: *x, y: *y }, *dy);
        }
        Step::Key(name) => {
            let key = match name.as_str() {
                "Enter" => UiKey::Enter,
                "Escape" => UiKey::Escape,
                "Tab" => UiKey::Tab { shift: false },
                "ShiftTab" => UiKey::Tab { shift: true },
                "Space" => UiKey::Space { shift: false },
                "Up" => UiKey::Up { shift: false },
                "Down" => UiKey::Down { shift: false },
                "Left" => UiKey::Left {
                    shift: false,
                    ctrl: false,
                },
                "Right" => UiKey::Right {
                    shift: false,
                    ctrl: false,
                },
                "PageUp" => UiKey::PageUp,
                "PageDown" => UiKey::PageDown,
                _ => return Err(format!("unknown key {name:?}")),
            };
            app.dispatch_key(key);
        }
    }
    gacast_ui::scenario::settle(&built.ui, &mut built.app);
    Ok(())
}

fn parse_layout(value: &str) -> Result<LayoutId, String> {
    LayoutId::from_code(value).ok_or_else(|| {
        let ids: Vec<_> = LayoutId::iter().map(LayoutId::code).collect();
        format!("{value:?} is not a layout: use {}", ids.join(", "))
    })
}

fn render(
    scenario: Scenario,
    cli: &Cli,
    png: Option<PathBuf>,
    json: Option<PathBuf>,
) -> Result<(), String> {
    let mut built = build_with(scenario, cli.locale, cli.layout)?;
    let (width, height) = scenario.size();
    built.app.resize(
        cli.width.unwrap_or(width) as f32,
        cli.height.unwrap_or(height) as f32,
    );
    built.app.set_scale(cli.scale);
    built.ui.sync(&mut built.app);
    built.app.frame();
    if cli.check {
        check(scenario, &built).map_err(|e| format!("{}: check failed: {e}", scenario.name()))?;
    }
    if let Some(id) = cli.switch_to {
        built.ui.choose_layout(id);
        // A window polls its theme binding in the frame, before or after the host's update
        // callback. The frame first is the order `sync` alone does not cover.
        built.app.frame();
        built.ui.sync(&mut built.app);
        built.app.frame();
    }
    // Tab first, so `--tab 8 --step key:Down` presses Down on the eighth stop.
    for _ in 0..cli.tab {
        built.app.focus_step(false);
    }
    // What the focus came into may rebuild a region, as a window's next update does: a
    // message row shows its actions for the keyboard.
    if cli.tab > 0 {
        built.ui.sync(&mut built.app);
    }
    for step in &cli.step {
        run_step(&mut built, step)?;
    }
    if let Some((x, y)) = cli.hover {
        built.app.update_pointer_proximity(Point { x, y });
        // What the pointer came onto may rebuild a region, as a window's next update does.
        built.ui.sync(&mut built.app);
    }
    if cli.tab > 0 || cli.hover.is_some() || !cli.step.is_empty() {
        built.app.frame();
    }
    if let Some(path) = json {
        built
            .app
            .dump_a11y(&path)
            .map_err(|e| format!("a11y dump: {e}"))?;
    }
    if let Some(path) = png {
        built
            .app
            .render_to_png(&path)
            .map_err(|e| format!("render {}: {e}", path.display()))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.list {
        for scenario in Scenario::iter() {
            println!("{}", scenario.name());
        }
        return ExitCode::SUCCESS;
    }
    let result = if cli.all {
        std::fs::create_dir_all(&cli.out_dir)
            .map_err(|e| format!("create {}: {e}", cli.out_dir.display()))
            .and_then(|()| {
                Scenario::iter().try_for_each(|scenario| {
                    let png =
                        (!cli.no_png).then(|| cli.out_dir.join(format!("{}.png", scenario.name())));
                    let json = Some(cli.out_dir.join(format!("{}.json", scenario.name())));
                    render(scenario, &cli, png, json)
                })
            })
    } else if let Some(scenario) = cli.scenario {
        if cli.window {
            build_with(scenario, cli.locale, cli.layout).and_then(|built| {
                let ui = built.ui.clone();
                let switch_to = cli.switch_to;
                let started = std::time::Instant::now();
                let mut switched = false;
                built
                    .app
                    .run_windowed_with_viewport_updates("gacast", move |_| {
                        // With --switch-to the window changes its layout by itself after a
                        // few seconds, as a click in the Appearance list would.
                        if let Some(id) = switch_to
                            && !switched
                            && started.elapsed() > std::time::Duration::from_secs(4)
                        {
                            switched = true;
                            ui.choose_layout(id);
                        }
                        ui.updates()
                    })
                    .map_err(|e| format!("window: {e}"))
            })
        } else {
            let png = (!cli.no_png).then(|| {
                cli.out
                    .clone()
                    .unwrap_or_else(|| format!("{}.png", scenario.name()).into())
            });
            render(scenario, &cli, png, cli.dump_a11y.clone())
        }
    } else {
        Err("one of --scenario, --all or --list is required".to_owned())
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
