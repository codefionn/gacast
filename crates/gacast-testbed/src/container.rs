//! Shared container helpers: image pulls, create-and-start with uploaded
//! files, readiness polling, exec and log tails.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bollard::Docker;
use bollard::models::{
    ContainerCreateBody, EndpointSettings, HostConfig, NetworkingConfig, PortBinding,
};
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, CreateImageOptionsBuilder, LogsOptionsBuilder,
    UploadToContainerOptionsBuilder,
};
use futures_util::StreamExt;

use crate::{Error, Result};

/// A pinned image.
#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub name: &'static str,
    pub tag: &'static str,
}

impl Image {
    pub fn reference(&self) -> String {
        format!("{}:{}", self.name, self.tag)
    }
}

/// Pull `image` unless the engine already has it.
///
/// A registry that drops the connection ("EOF" from ghcr.io, as on 2026-12-02) fails every
/// test that needs the image, so a failed pull is tried again a few times, about two
/// minutes in all. An image the registry says it does not have fails at once.
pub async fn pull_image(docker: &Docker, image: Image) -> Result<()> {
    if docker
        .inspect_image(
            &image.reference(),
            None::<bollard::query_parameters::InspectImageOptions>,
        )
        .await
        .is_ok()
    {
        return Ok(());
    }
    let mut waits = PULL_WAITS.iter();
    loop {
        match pull_once(docker, image).await {
            Err(e) if !is_missing_image(&e) => match waits.next() {
                Some(&secs) => {
                    eprintln!(
                        "gacast-testbed: pulling {} again in {secs} s after: {e}",
                        image.reference()
                    );
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                }
                None => return Err(e),
            },
            other => return other,
        }
    }
}

/// Seconds to wait before each further try of a pull.
const PULL_WAITS: [u64; 4] = [5, 15, 30, 60];

async fn pull_once(docker: &Docker, image: Image) -> Result<()> {
    let opts = CreateImageOptionsBuilder::new()
        .from_image(image.name)
        .tag(image.tag)
        .build();
    let mut stream = docker.create_image(Some(opts), None, None);
    while let Some(item) = stream.next().await {
        item?;
    }
    Ok(())
}

/// Whether a pull failed because the registry has no such image or refuses it, which no
/// second try changes.
fn is_missing_image(e: &Error) -> bool {
    let text = e.to_string().to_lowercase();
    ["manifest unknown", "not found", "unauthorized", "denied"]
        .iter()
        .any(|m| text.contains(m))
}

/// What to create. `port` publishes `container_port` on 127.0.0.1, on
/// `host_port` or, when that is `None`, on a random port.
pub struct Spec {
    pub name: String,
    pub image: Image,
    pub env: Vec<String>,
    pub cmd: Option<Vec<String>>,
    pub labels: HashMap<String, String>,
    pub network: String,
    pub port: Option<Port>,
    /// Files uploaded under `files_dir` before the container starts.
    pub files_dir: String,
    pub files: Vec<(String, String)>,
    /// Extra DNS names the container answers to on `network`.
    pub aliases: Vec<String>,
    /// More published ports, as `("7882/udp", host_port)`. The container listens on the same
    /// number as the host, which is what a service needs that tells its peers its own port.
    pub extra_ports: Vec<(String, u16)>,
    /// Name of a container whose network namespace this one joins. Its ports, DNS names and
    /// loopback are shared, so `port`, `extra_ports` and `aliases` belong on that container.
    pub join_network_of: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Port {
    pub container: &'static str,
    pub host: Option<u16>,
}

pub struct Started {
    pub container: String,
    pub host_port: Option<u16>,
}

/// A tar of `files`, each under `dir` (an absolute container path), to unpack at `/`.
///
/// The upload goes to `/` rather than to `dir` itself, because `dir` may not exist yet in a
/// created container: an image `VOLUME` such as Synapse's `/data` is mounted only at start
/// on Docker Engine 29, which answers an upload to it with "Could not find the file". The
/// engine copies what the container holds at the mount point into the new volume at start.
fn tar_of(dir: &str, files: &[(String, String)]) -> Result<Vec<u8>> {
    let dir = dir.trim_matches('/');
    let mut builder = tar::Builder::new(Vec::new());
    for (name, body) in files {
        let name = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_cksum();
        builder
            .append_data(&mut h, &name, body.as_bytes())
            .map_err(|e| Error::Other(format!("building config tar: {e}")))?;
    }
    builder
        .into_inner()
        .map_err(|e| Error::Other(format!("building config tar: {e}")))
}

/// Create the container, upload its files, start it, and report the
/// published host port.
pub async fn create_and_start(docker: &Docker, spec: Spec) -> Result<Started> {
    pull_image(docker, spec.image).await?;
    let mut bindings: Vec<(String, String)> = spec
        .port
        .iter()
        .map(|p| {
            (
                p.container.to_string(),
                p.host.map(|h| h.to_string()).unwrap_or_default(),
            )
        })
        .collect();
    bindings.extend(
        spec.extra_ports
            .iter()
            .map(|(c, h)| (c.clone(), h.to_string())),
    );
    let exposed: Vec<String> = bindings.iter().map(|(c, _)| c.clone()).collect();
    let port_bindings = (!bindings.is_empty()).then(|| {
        bindings
            .into_iter()
            .map(|(container, host_port)| {
                (
                    container,
                    Some(vec![PortBinding {
                        host_ip: Some("127.0.0.1".to_string()),
                        host_port: Some(host_port),
                    }]),
                )
            })
            .collect::<HashMap<_, _>>()
    });
    let network_mode = match &spec.join_network_of {
        Some(other) => format!("container:{other}"),
        None => spec.network.clone(),
    };
    let body = ContainerCreateBody {
        image: Some(spec.image.reference()),
        env: Some(spec.env),
        cmd: spec.cmd,
        exposed_ports: (!exposed.is_empty()).then_some(exposed),
        labels: Some(spec.labels),
        host_config: Some(HostConfig {
            network_mode: Some(network_mode),
            port_bindings,
            ..Default::default()
        }),
        networking_config: (!spec.aliases.is_empty() && spec.join_network_of.is_none()).then(
            || NetworkingConfig {
                endpoints_config: Some(HashMap::from([(
                    spec.network.clone(),
                    EndpointSettings {
                        aliases: Some(spec.aliases.clone()),
                        ..Default::default()
                    },
                )])),
            },
        ),
        ..Default::default()
    };
    let opts = CreateContainerOptionsBuilder::new()
        .name(&spec.name)
        .build();
    docker.create_container(Some(opts), body).await?;
    if !spec.files.is_empty() {
        let up = UploadToContainerOptionsBuilder::new().path("/").build();
        docker
            .upload_to_container(
                &spec.name,
                Some(up),
                bollard::body_full(tar_of(&spec.files_dir, &spec.files)?.into()),
            )
            .await?;
    }
    docker.start_container(&spec.name, None).await?;
    let host_port = match spec.port {
        Some(p) => {
            let info = docker.inspect_container(&spec.name, None).await?;
            Some(published_port(&info, p.container).ok_or_else(|| {
                Error::Other(format!("no host port published for {}", p.container))
            })?)
        }
        None => None,
    };
    Ok(Started {
        container: spec.name,
        host_port,
    })
}

pub fn published_port(
    info: &bollard::models::ContainerInspectResponse,
    container_port: &str,
) -> Option<u16> {
    let ports = info.network_settings.as_ref()?.ports.as_ref()?;
    let binding = ports.get(container_port)?.as_ref()?.first()?;
    binding.host_port.as_ref()?.parse().ok()
}

/// Poll `url` until it answers with a success status.
pub async fn wait_http(
    docker: &Docker,
    http: &reqwest::Client,
    container: &str,
    url: &url::Url,
    what: &str,
    timeout: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(r) = http.get(url.clone()).send().await
            && r.status().is_success()
        {
            return Ok(());
        }
        let running = docker
            .inspect_container(container, None)
            .await
            .ok()
            .and_then(|i| i.state)
            .and_then(|s| s.running)
            .unwrap_or(true);
        if !running || Instant::now() >= deadline {
            let logs = tail_logs(docker, container).await;
            return Err(Error::Timeout(format!(
                "{what} did not answer {url} (container running: {running}, limit {}s). Log tail:\n{logs}",
                timeout.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

pub async fn tail_logs(docker: &Docker, container: &str) -> String {
    let opts = LogsOptionsBuilder::new().stdout(true).stderr(true).build();
    let mut stream = docker.logs(container, Some(opts));
    let mut lines = Vec::new();
    while let Some(Ok(chunk)) = stream.next().await {
        lines.push(chunk.to_string());
    }
    let n = lines.len().saturating_sub(40);
    lines[n..].concat()
}

/// Run `cmd` inside a running container. Returns the exit code and the
/// combined output.
pub async fn exec(docker: &Docker, container: &str, cmd: &[&str]) -> Result<(i64, String)> {
    use bollard::exec::{CreateExecOptions, StartExecResults};
    let created = docker
        .create_exec(
            container,
            CreateExecOptions {
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                cmd: Some(cmd.iter().map(|s| s.to_string()).collect()),
                ..Default::default()
            },
        )
        .await?;
    let mut out = String::new();
    if let StartExecResults::Attached { mut output, .. } =
        docker.start_exec(&created.id, None).await?
    {
        while let Some(chunk) = output.next().await {
            out.push_str(&chunk?.to_string());
        }
    }
    let info = docker.inspect_exec(&created.id).await?;
    Ok((info.exit_code.unwrap_or(-1), out))
}

/// Run a one-shot container to completion and return its stdout. The
/// container is removed afterwards.
pub async fn run_once(docker: &Docker, spec: Spec) -> Result<String> {
    let name = spec.name.clone();
    pull_image(docker, spec.image).await?;
    let started = create_and_start(docker, spec).await?;
    let mut wait = docker.wait_container(
        &started.container,
        None::<bollard::query_parameters::WaitContainerOptions>,
    );
    while let Some(r) = wait.next().await {
        let _ = r;
    }
    let opts = LogsOptionsBuilder::new().stdout(true).build();
    let mut stream = docker.logs(&name, Some(opts));
    let mut out = String::new();
    while let Some(Ok(chunk)) = stream.next().await {
        out.push_str(&chunk.to_string());
    }
    let rm = bollard::query_parameters::RemoveContainerOptionsBuilder::new()
        .force(true)
        .v(true)
        .build();
    docker.remove_container(&name, Some(rm)).await?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_registry_connection_is_tried_again_and_a_missing_image_is_not() {
        let dropped = Error::Other(
            "failed to resolve reference \"ghcr.io/dexidp/dex:v2.46.0\": failed to do request: \
             Head \"https://ghcr.io/v2/dexidp/dex/manifests/v2.46.0\": EOF"
                .into(),
        );
        assert!(!is_missing_image(&dropped));
        let missing = Error::Other("manifest unknown: manifest unknown".into());
        assert!(is_missing_image(&missing));
    }
}
