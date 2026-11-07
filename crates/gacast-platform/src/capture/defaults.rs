//! The sink and the source PipeWire uses by default, named as the devices themselves.
//!
//! cpal on Linux lists the sound server as devices of its own: "default", "pipewire" and
//! "pulse". They play to and record from whatever sink and source the server uses by
//! default at the time. WirePlumber keeps those in the "default" metadata object as
//! `default.audio.sink` and `default.audio.source`, each a JSON object with the node's
//! `name`. The node's `node.description` is the name people know the device by, so that is
//! what comes out.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pipewire as pw;
use pw::metadata::{Metadata, MetadataListener};
use pw::types::ObjectType;

use super::linux::pipewire_init;
use crate::audio::AudioDefaults;

/// How often the loop looks at the stop flag.
const TICK: Duration = Duration::from_millis(200);

const SINK_KEY: &str = "default.audio.sink";
const SOURCE_KEY: &str = "default.audio.source";

#[derive(Default)]
struct State {
    /// `node.name` to the name people know the node by, for every audio node.
    nodes: HashMap<String, String>,
    /// Registry ids of those nodes, so a removed one goes from `nodes` too.
    ids: HashMap<u32, String>,
    /// The `node.name` of the default sink and source.
    sink: Option<String>,
    source: Option<String>,
    /// The "default" metadata object, bound, and its listener.
    metadata: Option<(Metadata, MetadataListener)>,
    /// Both roundtrips are done: the metadata object is bound and has told its values.
    synced: bool,
    last: Option<AudioDefaults>,
}

impl State {
    fn named(&self, node: Option<&String>) -> Option<String> {
        let node = node?;
        Some(
            self.nodes
                .get(node)
                .cloned()
                .unwrap_or_else(|| node.clone()),
        )
    }

    fn defaults(&self) -> AudioDefaults {
        AudioDefaults {
            input: self.named(self.source.as_ref()),
            output: self.named(self.sink.as_ref()),
        }
    }
}

/// The `name` of a metadata value like `{"name":"alsa_output.pci-0000_00_1f.3.analog-stereo"}`.
fn node_name(value: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(value).ok()?;
    v.get("name")?.as_str().map(str::to_owned)
}

/// Whether a node of this `media.class` is something cpal's server devices play to or
/// record from.
fn audio_node(class: &str) -> bool {
    class.starts_with("Audio/Sink") || class.starts_with("Audio/Source") || class == "Audio/Duplex"
}

/// Reads the defaults and hands them to `changed`: once both are known, and again on every
/// change. With `once` it returns after the first time. Otherwise it runs until `stop` is
/// on or the connection to PipeWire breaks.
///
/// # Errors
///
/// When PipeWire is missing or the connection fails.
pub(crate) fn watch(
    stop: Arc<AtomicBool>,
    once: bool,
    changed: impl FnMut(AudioDefaults) + 'static,
) -> Result<(), String> {
    pipewire_init().map_err(|e| e.to_string())?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("loop: {e}"))?;
    let context =
        pw::context::ContextRc::new(&mainloop, None).map_err(|e| format!("context: {e}"))?;
    let core = context
        .connect_rc(None)
        .map_err(|e| format!("connect: {e}"))?;
    let registry = core
        .get_registry_rc()
        .map_err(|e| format!("registry: {e}"))?;

    let state = Rc::new(RefCell::new(State::default()));
    let changed = Rc::new(RefCell::new(changed));
    // Tells `changed` when the defaults differ from what it last heard.
    let report: Rc<dyn Fn()> = {
        let (state, changed, mainloop) = (state.clone(), changed.clone(), mainloop.clone());
        Rc::new(move || {
            let now = {
                let mut s = state.borrow_mut();
                if !s.synced {
                    return;
                }
                let now = s.defaults();
                if s.last.as_ref() == Some(&now) {
                    return;
                }
                s.last = Some(now.clone());
                now
            };
            (changed.borrow_mut())(now);
            if once {
                mainloop.quit();
            }
        })
    };

    let _registry_listener = registry
        .add_listener_local()
        .global({
            let (state, registry, report) = (state.clone(), registry.downgrade(), report.clone());
            move |global| {
                let Some(props) = global.props else { return };
                match global.type_ {
                    ObjectType::Node => {
                        let (Some(class), Some(name)) =
                            (props.get("media.class"), props.get("node.name"))
                        else {
                            return;
                        };
                        if !audio_node(class) {
                            return;
                        }
                        let shown = props
                            .get("node.description")
                            .or_else(|| props.get("node.nick"))
                            .unwrap_or(name);
                        {
                            let mut s = state.borrow_mut();
                            s.nodes.insert(name.to_owned(), shown.to_owned());
                            s.ids.insert(global.id, name.to_owned());
                        }
                        report();
                    }
                    ObjectType::Metadata => {
                        if props.get("metadata.name") != Some("default")
                            || state.borrow().metadata.is_some()
                        {
                            return;
                        }
                        let Some(registry) = registry.upgrade() else {
                            return;
                        };
                        let metadata: Metadata = match registry.bind(global) {
                            Ok(m) => m,
                            Err(e) => {
                                log::warn!("could not read PipeWire's default devices: {e}");
                                return;
                            }
                        };
                        let listener = metadata
                            .add_listener_local()
                            .property({
                                let (state, report) = (state.clone(), report.clone());
                                move |subject, key, _type, value| {
                                    if subject != pw::core::PW_ID_CORE {
                                        return 0;
                                    }
                                    {
                                        let mut s = state.borrow_mut();
                                        match key {
                                            // All of them went.
                                            None => {
                                                s.sink = None;
                                                s.source = None;
                                            }
                                            Some(SINK_KEY) => s.sink = value.and_then(node_name),
                                            Some(SOURCE_KEY) => {
                                                s.source = value.and_then(node_name);
                                            }
                                            Some(_) => return 0,
                                        }
                                    }
                                    report();
                                    0
                                }
                            })
                            .register();
                        state.borrow_mut().metadata = Some((metadata, listener));
                    }
                    _ => {}
                }
            }
        })
        .global_remove({
            let (state, report) = (state.clone(), report.clone());
            move |id| {
                {
                    let mut s = state.borrow_mut();
                    if let Some(name) = s.ids.remove(&id) {
                        s.nodes.remove(&name);
                    }
                }
                report();
            }
        })
        .register();

    // The first roundtrip lists the globals and binds the metadata object; the second one
    // brings the metadata's values.
    let first = core.sync(0).map_err(|e| format!("sync: {e}"))?;
    let second = Rc::new(std::cell::Cell::new(None));
    let _core_listener = core
        .add_listener_local()
        .done({
            let (core, state, report, second, mainloop) = (
                core.clone(),
                state.clone(),
                report.clone(),
                second.clone(),
                mainloop.clone(),
            );
            move |id, seq| {
                if id != pw::core::PW_ID_CORE {
                    return;
                }
                if seq == first {
                    match core.sync(0) {
                        Ok(next) => second.set(Some(next)),
                        Err(e) => {
                            log::warn!("PipeWire roundtrip failed: {e}");
                            mainloop.quit();
                        }
                    }
                } else if second.get() == Some(seq) {
                    state.borrow_mut().synced = true;
                    report();
                }
            }
        })
        .error({
            let mainloop = mainloop.clone();
            move |id, _seq, res, msg| {
                if id == pw::core::PW_ID_CORE {
                    log::warn!("PipeWire closed the connection ({res}): {msg}");
                    mainloop.quit();
                }
            }
        })
        .register();

    let quit_loop = mainloop.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        if stop.load(Ordering::Acquire) {
            quit_loop.quit();
        }
    });
    let _ = timer.update_timer(Some(TICK), Some(TICK));
    mainloop.run();
    drop(timer);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_node_name_comes_out_of_the_metadata_value() {
        assert_eq!(
            node_name(r#"{"name":"alsa_output.usb-X-00.analog-stereo"}"#).as_deref(),
            Some("alsa_output.usb-X-00.analog-stereo")
        );
        assert_eq!(
            node_name(r#"{ "name": "a \"b\"" }"#).as_deref(),
            Some("a \"b\"")
        );
        assert_eq!(node_name("not json"), None);
        assert_eq!(node_name(r#"{"other":"x"}"#), None);
    }

    #[test]
    fn only_audio_nodes_count() {
        assert!(audio_node("Audio/Sink"));
        assert!(audio_node("Audio/Source"));
        assert!(audio_node("Audio/Source/Virtual"));
        assert!(audio_node("Audio/Duplex"));
        assert!(!audio_node("Video/Source"));
        assert!(!audio_node("Stream/Output/Audio"));
    }
}
