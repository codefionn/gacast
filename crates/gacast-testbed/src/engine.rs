//! Engine discovery, run labels and cleanup of leftover resources.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use bollard::Docker;
use bollard::query_parameters::{
    ListContainersOptionsBuilder, ListNetworksOptionsBuilder, RemoveContainerOptionsBuilder,
};
use sysinfo::{Pid, ProcessesToUpdate, System};

use crate::{Error, Result};

pub const LABEL_MARK: &str = "gacast.testbed";
pub const LABEL_RUN: &str = "gacast.testbed.run";
pub const LABEL_PID: &str = "gacast.testbed.pid";
pub const LABEL_HOST: &str = "gacast.testbed.host";

const DOCKER_SOCK: &str = "/var/run/docker.sock";
/// Docker Desktop's named pipe on Windows, which has no `/var/run/docker.sock`.
const DOCKER_PIPE: &str = "npipe:////./pipe/docker_engine";

/// Request timeout for the engine. Image pulls are one long request.
const ENGINE_TIMEOUT: Duration = Duration::from_secs(900);

/// A container engine endpoint (Docker or Podman, same API).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    host: String,
}

/// Candidate endpoints in discovery order, as `(source, host)`.
///
/// `DOCKER_HOST` if set, else Docker Desktop's named pipe on Windows, else
/// `/var/run/docker.sock` if it exists, else the rootless Podman socket under
/// `$XDG_RUNTIME_DIR`.
pub fn candidates(
    docker_host: Option<&str>,
    docker_pipe: bool,
    docker_sock_exists: bool,
    xdg_runtime_dir: Option<&str>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(h) = docker_host.filter(|h| !h.is_empty()) {
        out.push(("DOCKER_HOST".to_string(), h.to_string()));
    }
    if docker_pipe {
        out.push((DOCKER_PIPE.to_string(), DOCKER_PIPE.to_string()));
    }
    if docker_sock_exists {
        out.push((DOCKER_SOCK.to_string(), format!("unix://{DOCKER_SOCK}")));
    }
    if let Some(x) = xdg_runtime_dir.filter(|x| !x.is_empty()) {
        out.push((
            format!("{x}/podman/podman.sock"),
            format!("unix://{x}/podman/podman.sock"),
        ));
    }
    out
}

impl Engine {
    pub fn from_host(host: impl Into<String>) -> Self {
        Self { host: host.into() }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// Pick the first endpoint that answers a ping.
    pub async fn discover() -> Result<Self> {
        let docker_host = std::env::var("DOCKER_HOST").ok();
        let xdg = std::env::var("XDG_RUNTIME_DIR").ok();
        let cands = candidates(
            docker_host.as_deref(),
            cfg!(windows),
            Path::new(DOCKER_SOCK).exists(),
            xdg.as_deref(),
        );
        let mut notes = Vec::new();
        for (source, host) in cands {
            let engine = Engine::from_host(host);
            match engine.connect() {
                Ok(d) => match d.ping().await {
                    Ok(_) => return Ok(engine),
                    Err(e) => notes.push(format!("{source}: {e}")),
                },
                Err(e) => notes.push(format!("{source}: {e}")),
            }
        }
        let detail = if notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", notes.join("; "))
        };
        Err(Error::NoEngine(format!(
            "no container engine found. Tried DOCKER_HOST, {DOCKER_PIPE} (Windows), {DOCKER_SOCK} and \
             $XDG_RUNTIME_DIR/podman/podman.sock{detail}"
        )))
    }

    pub fn connect(&self) -> Result<Docker> {
        Ok(Docker::connect_with_host(&self.host)?.with_timeout(ENGINE_TIMEOUT))
    }
}

pub fn run_labels(run_id: &str, pid: u32, host: &str) -> HashMap<String, String> {
    HashMap::from([
        (LABEL_MARK.to_string(), "1".to_string()),
        (LABEL_RUN.to_string(), run_id.to_string()),
        (LABEL_PID.to_string(), pid.to_string()),
        (LABEL_HOST.to_string(), host.to_string()),
    ])
}

pub fn local_hostname() -> String {
    hostname::get()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "unknown".to_string())
}

/// True if a process with this pid exists.
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let pid = Pid::from_u32(pid);
    // Without a process list, say alive: a stale run left behind beats a live one removed.
    let Ok(mut sys) = System::new() else {
        return true;
    };
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    sys.process(pid).is_some()
}

/// A run is stale when it was started on `host` by a process that is gone.
/// Anything with missing or unparseable labels is left alone.
pub fn is_stale(labels: &HashMap<String, String>, host: &str) -> bool {
    if labels.get(LABEL_MARK).map(String::as_str) != Some("1") {
        return false;
    }
    if labels.get(LABEL_HOST).map(String::as_str) != Some(host) {
        return false;
    }
    match labels.get(LABEL_PID).and_then(|p| p.parse::<u32>().ok()) {
        Some(pid) => !pid_alive(pid),
        None => false,
    }
}

fn label_filter(label: String) -> HashMap<String, Vec<String>> {
    HashMap::from([("label".to_string(), vec![label])])
}

fn ignore_not_found(r: std::result::Result<(), bollard::errors::Error>) -> Result<()> {
    match r {
        Err(bollard::errors::Error::DockerResponseServerError {
            status_code: 404, ..
        }) => Ok(()),
        other => Ok(other?),
    }
}

/// Removes `ids`. A container that shares the network of another one (the LiveKit stack's
/// jwt service) must go before the one it joins, and the list has no such order, so what
/// fails is tried again once the others are gone.
async fn remove_containers_by_id(docker: &Docker, mut ids: Vec<String>) -> Result<()> {
    for pass in 0..3 {
        let mut failed = Vec::new();
        let mut last = None;
        for id in ids {
            if let Err(e) = remove_container(docker, &id).await {
                last = Some(e);
                failed.push(id);
            }
        }
        match last {
            None => return Ok(()),
            Some(e) if pass == 2 => return Err(e),
            Some(_) => ids = failed,
        }
    }
    Ok(())
}

async fn remove_container(docker: &Docker, id: &str) -> Result<()> {
    let opts = RemoveContainerOptionsBuilder::new()
        .force(true)
        .v(true)
        .build();
    match docker.remove_container(id, Some(opts)).await {
        // Another test's start removes the same stale container: it goes either way.
        Err(bollard::errors::Error::DockerResponseServerError {
            status_code: 409,
            message,
        }) if message.contains("already in progress") => Ok(()),
        other => ignore_not_found(other),
    }
}

async fn remove_network(docker: &Docker, id: &str) -> Result<()> {
    ignore_not_found(docker.remove_network(id).await)
}

/// Remove containers and networks of stale runs on this host. Returns the
/// run ids that were cleaned. Resources of live runs are not touched.
pub async fn cleanup_stale(docker: &Docker) -> Result<Vec<String>> {
    let host = local_hostname();
    let mark = format!("{LABEL_MARK}=1");
    let mut runs = Vec::new();

    let opts = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&label_filter(mark.clone()))
        .build();
    let mut stale = Vec::new();
    for c in docker.list_containers(Some(opts)).await? {
        let labels = c.labels.unwrap_or_default();
        if is_stale(&labels, &host) {
            stale.extend(c.id.clone());
            if let Some(r) = labels.get(LABEL_RUN) {
                runs.push(r.clone());
            }
        }
    }
    remove_containers_by_id(docker, stale).await?;

    let opts = ListNetworksOptionsBuilder::new()
        .filters(&label_filter(mark))
        .build();
    for n in docker.list_networks(Some(opts)).await? {
        let labels = n.labels.unwrap_or_default();
        if is_stale(&labels, &host) {
            if let Some(id) = n.id.as_ref().or(n.name.as_ref()) {
                remove_network(docker, id).await?;
            }
            if let Some(r) = labels.get(LABEL_RUN) {
                runs.push(r.clone());
            }
        }
    }
    runs.sort();
    runs.dedup();
    Ok(runs)
}

/// Removes the run's containers but keeps its network, so the stack can be
/// started again under the same run id. [`remove_run`] removes both.
pub async fn remove_containers(docker: &Docker, run_id: &str) -> Result<()> {
    let filter = label_filter(format!("{LABEL_RUN}={run_id}"));
    let opts = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&filter)
        .build();
    let ids = docker
        .list_containers(Some(opts))
        .await?
        .into_iter()
        .filter_map(|c| c.id)
        .collect();
    remove_containers_by_id(docker, ids).await?;
    Ok(())
}

/// Removes every container and network labelled with this run id.
pub async fn remove_run(docker: &Docker, run_id: &str) -> Result<()> {
    let filter = label_filter(format!("{LABEL_RUN}={run_id}"));
    let opts = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&filter)
        .build();
    let ids = docker
        .list_containers(Some(opts))
        .await?
        .into_iter()
        .filter_map(|c| c.id)
        .collect();
    remove_containers_by_id(docker, ids).await?;
    let opts = ListNetworksOptionsBuilder::new().filters(&filter).build();
    for n in docker.list_networks(Some(opts)).await? {
        if let Some(id) = n.id.as_ref().or(n.name.as_ref()) {
            remove_network(docker, id).await?;
        }
    }
    Ok(())
}

/// Names of containers and networks still labelled with this run id.
pub async fn leftovers(docker: &Docker, run_id: &str) -> Result<Vec<String>> {
    let filter = label_filter(format!("{LABEL_RUN}={run_id}"));
    let mut out = Vec::new();
    let opts = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&filter)
        .build();
    for c in docker.list_containers(Some(opts)).await? {
        out.push(format!("container {}", c.id.unwrap_or_default()));
    }
    let opts = ListNetworksOptionsBuilder::new().filters(&filter).build();
    for n in docker.list_networks(Some(opts)).await? {
        out.push(format!("network {}", n.name.unwrap_or_default()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_order() {
        let c = candidates(Some("tcp://h:1"), true, true, Some("/run/user/1000"));
        let hosts: Vec<_> = c.iter().map(|c| c.1.as_str()).collect();
        assert_eq!(
            hosts,
            [
                "tcp://h:1",
                "npipe:////./pipe/docker_engine",
                "unix:///var/run/docker.sock",
                "unix:///run/user/1000/podman/podman.sock"
            ]
        );
        let c = candidates(None, false, false, Some("/run/user/1000"));
        assert_eq!(c.len(), 1);
        assert!(candidates(None, false, false, None).is_empty());
    }

    #[test]
    fn stale_logic() {
        let host = "box";
        let mine = run_labels("r", std::process::id(), host);
        assert!(!is_stale(&mine, host));
        let dead = run_labels("r", u32::MAX, host);
        assert!(is_stale(&dead, host));
        let other_host = run_labels("r", u32::MAX, "elsewhere");
        assert!(!is_stale(&other_host, host));
        assert!(!is_stale(&HashMap::new(), host));
    }
}
