//! A static web server on the run's network, for features where the homeserver fetches a
//! page itself, like URL previews. It is reachable from the homeserver containers by its
//! container name and not published to the host.

use std::collections::HashMap;
use std::time::Duration;

use base64::Engine as _;
use bollard::Docker;
use url::Url;

use crate::container::{self, Spec};
use crate::{Error, Result, conduit};

/// The directory nginx serves.
const ROOT: &str = "/usr/share/nginx/html";
const READY_TIMEOUT: Duration = Duration::from_secs(60);

pub fn container_name(run_id: &str) -> String {
    format!("{run_id}-web")
}

/// Starts nginx serving `files` (path under the root, bytes) and returns its base URL as the
/// homeserver sees it.
pub async fn launch(
    docker: &Docker,
    run_id: &str,
    labels: HashMap<String, String>,
    files: &[(&str, &[u8])],
) -> Result<Url> {
    let name = container_name(run_id);
    // The container takes text files only, so every file goes up in base64 and is decoded
    // inside.
    let encoded = files
        .iter()
        .map(|(path, bytes)| {
            let text = base64::engine::general_purpose::STANDARD.encode(bytes);
            (format!("{path}.b64"), text)
        })
        .collect();
    let spec = Spec {
        name: name.clone(),
        image: conduit::NGINX,
        env: Vec::new(),
        cmd: None,
        labels,
        network: run_id.to_string(),
        port: None,
        files_dir: ROOT.to_string(),
        files: encoded,
        aliases: Vec::new(),
        extra_ports: Vec::new(),
        join_network_of: None,
    };
    container::create_and_start(docker, spec).await?;
    for (path, _) in files {
        let script = format!("base64 -d {ROOT}/{path}.b64 > {ROOT}/{path}");
        let (code, out) = container::exec(docker, &name, &["sh", "-c", &script]).await?;
        if code != 0 {
            return Err(Error::Other(format!("decoding {path} failed: {out}")));
        }
    }
    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    loop {
        let (code, _) = container::exec(
            docker,
            &name,
            &["wget", "-q", "-O", "/dev/null", "http://127.0.0.1/"],
        )
        .await?;
        // 0 or a 403/404 for the bare root: nginx answers either way.
        if code == 0 || code == 8 {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            return Err(Error::Other("the web server did not start".into()));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(Url::parse(&format!("http://{name}/"))?)
}
