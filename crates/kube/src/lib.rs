use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error(String);

impl Error {
    fn new(msg: impl Into<String>) -> Self {
        Error(msg.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error(e.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub cpu: String,
    pub memory: String,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            cpu: "2".into(),
            memory: "2Gi".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub namespace: String,
    pub agent_image: String,
    pub pvc_name: String,
    pub limits: Limits,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            namespace: "default".into(),
            agent_image: "factory:latest".into(),
            pvc_name: "factory-data".into(),
            limits: Limits::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Missing,
    Pending,
    Running,
    Succeeded,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    pub timestamp: String,
    pub line: String,
}

#[derive(Clone)]
pub struct Kube {
    base_url: String,
    client: reqwest::Client,
    config: Config,
    token_path: Option<PathBuf>,
    release: Option<String>,
}

impl Kube {
    pub fn in_cluster(config: Config) -> Result<Self> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .map_err(|_| Error::new("KUBERNETES_SERVICE_HOST not set"))?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let sa = Path::new("/var/run/secrets/kubernetes.io/serviceaccount");
        let ca = std::fs::read(sa.join("ca.crt"))?;
        let cert = reqwest::Certificate::from_pem(&ca)?;
        let client = reqwest::Client::builder()
            .add_root_certificate(cert)
            .timeout(Duration::from_secs(30))
            .build()?;
        let base_url = if host.contains(':') && !host.starts_with('[') {
            format!("https://[{host}]:{port}")
        } else {
            format!("https://{host}:{port}")
        };
        let release = std::env::var("TF_RELEASE").ok();
        if release.as_ref().is_some_and(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(Error::new("TF_RELEASE must be a SHA-256 digest"));
        }
        Ok(Kube {
            base_url,
            client,
            config,
            release,
            token_path: Some(sa.join("token")),
        })
    }

    pub fn with_base_url(base_url: impl Into<String>, config: Config) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Kube {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            client,
            config,
            release: None,
            token_path: None,
        })
    }

    pub fn with_token_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.token_path = Some(path.into());
        self
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    fn job_name(run_id: &str) -> String {
        format!("agent-{run_id}")
    }

    fn token(&self) -> Result<Option<String>> {
        match &self.token_path {
            Some(path) => Ok(Some(std::fs::read_to_string(path)?.trim().to_string())),
            None => Ok(None),
        }
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, String)> {
        let mut req = self
            .client
            .request(method, format!("{}{}", self.base_url, path));
        if let Some(token) = self.token()? {
            if !token.is_empty() {
                req = req.bearer_auth(token);
            }
        }
        if let Some(body) = body {
            req = req.json(body);
        }
        let resp = req.send().await?;
        let code = resp.status().as_u16();
        let text = resp.text().await?;
        Ok((code, text))
    }

    async fn get_json(&self, path: &str) -> Result<(u16, Value)> {
        let (code, text) = self.request(reqwest::Method::GET, path, None).await?;
        let value = if code == 200 {
            serde_json::from_str(&text).map_err(|e| Error::new(format!("bad json: {e}")))? 
        } else {
            Value::Null
        };
        Ok((code, value))
    }

    pub async fn start_job(&self, run_id: &str, token: &str, scripted: bool, timeout_secs: u64) -> Result<()> {
        let job = self.job_spec(run_id, token, scripted, timeout_secs);
        let path = format!(
            "/apis/batch/v1/namespaces/{}/jobs",
            self.config.namespace
        );
        let (code, _) = self
            .request(reqwest::Method::POST, &path, Some(&job))
            .await?;
        if code == 200 || code == 201 || code == 202 || code == 409 {
            Ok(())
        } else {
            Err(Error::new(format!("start_job failed: HTTP {code}")))
        }
    }

    fn job_spec(&self, run_id: &str, token: &str, scripted: bool, timeout_secs: u64) -> Value {
        let name = Self::job_name(run_id);
        let labels = json!({"app": "agent", "run": run_id});
        let mut env = vec![
            json!({"name": "MODEL_TOKEN", "value": token}),
            json!({"name": "HOME", "value": "/home/agent"}),
            json!({"name": "TF_SCRIPTED", "value": if scripted { "true" } else { "false" }}),
        ];
        if timeout_secs > 1800 {
            for name in ["TF_AGENT_OPENCODE_TIMEOUT_MS", "TF_AGENT_TEST_TIMEOUT_MS"] {
                env.push(json!({"name": name, "value": timeout_secs.saturating_mul(1000).to_string()}));
            }
        }
        let mut mounts = vec![
            json!({"name": "tmp", "mountPath": "/tmp"}),
            json!({"name": "home", "mountPath": "/home/agent"}),
            json!({"name": "work", "mountPath": "/work", "subPath": format!("runs/{run_id}")}),
        ];
        if let Some(release) = &self.release {
            mounts.push(json!({"name": "work", "mountPath": "/usr/local/bin/factory",
                "subPath": format!("releases/{release}"), "readOnly": true}));
        }
        json!({
            "apiVersion": "batch/v1",
            "kind": "Job",
            "metadata": {
                "name": name,
                "labels": labels,
            },
            "spec": {
                "backoffLimit": 0,
                "activeDeadlineSeconds": timeout_secs.max(1),
                "ttlSecondsAfterFinished": 3600,
                "template": {
                    "metadata": {"labels": labels},
                    "spec": {
                        "restartPolicy": "Never",
                        "automountServiceAccountToken": false,
                        "enableServiceLinks": false,
                        "dnsPolicy": "None",
                        "dnsConfig": {"nameservers": ["127.0.0.1"]},
                        "securityContext": {
                            "runAsNonRoot": true,
                            "runAsUser": 1000,
                            "runAsGroup": 1000,
                            "fsGroup": 1000,
                            "seccompProfile": {"type": "RuntimeDefault"},
                        },
                        "containers": [{
                            "name": "agent",
                            "image": self.config.agent_image,
                            "imagePullPolicy": "IfNotPresent",
                            "command": ["/usr/local/bin/factory", "agent"],
                            "env": env,
                            "resources": {
                                "requests": {"cpu": "250m", "memory": "512Mi"},
                                "limits": {
                                    "cpu": self.config.limits.cpu,
                                    "memory": self.config.limits.memory,
                                },
                            },
                            "securityContext": {
                                "runAsNonRoot": true,
                                "runAsUser": 1000,
                                "runAsGroup": 1000,
                                "readOnlyRootFilesystem": true,
                                "allowPrivilegeEscalation": false,
                                "capabilities": {"drop": ["ALL"]},
                                "seccompProfile": {"type": "RuntimeDefault"},
                            },
                            "volumeMounts": mounts,
                        }],
                        "volumes": [
                            {"name": "tmp", "emptyDir": {}},
                            {"name": "home", "emptyDir": {}},
                            {"name": "work", "persistentVolumeClaim": {"claimName": self.config.pvc_name}},
                        ],
                    },
                },
            },
        })
    }

    async fn pods(&self, run_id: &str) -> Result<Vec<Value>> {
        let selector = format!("app=agent,run={run_id}");
        let path = format!(
            "/api/v1/namespaces/{}/pods?labelSelector={}",
            self.config.namespace,
            urlencode(&selector)
        );
        let (code, value) = self.get_json(&path).await?;
        if code == 404 {
            return Ok(vec![]);
        }
        if code != 200 {
            return Err(Error::new(format!("list pods failed: HTTP {code}")));
        }
        Ok(value
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }

    async fn pod(&self, run_id: &str) -> Result<Option<Value>> {
        let mut pods = self.pods(run_id).await?;
        // Prefer the newest pod if a previous one exists.
        pods.sort_by_key(|p| {
            p.pointer("/metadata/creationTimestamp")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        });
        Ok(pods.pop())
    }

    pub async fn status(&self, run_id: &str) -> Result<Status> {
        let job_path = format!(
            "/apis/batch/v1/namespaces/{}/jobs/{}",
            self.config.namespace,
            Self::job_name(run_id)
        );
        let (code, job) = self.get_json(&job_path).await?;
        if code == 404 {
            // Maybe pods outlived the job; still report them if present.
            return match self.pod(run_id).await? {
                None => Ok(Status::Missing),
                Some(pod) => Ok(pod_status(&pod)),
            };
        }
        if code != 200 {
            return Err(Error::new(format!("get job failed: HTTP {code}")));
        }
        if job.pointer("/metadata/deletionTimestamp").and_then(Value::as_str).is_some() {
            return Ok(Status::Pending);
        }
        let pod = self.pod(run_id).await?;
        let pod_st = pod.as_ref().map(pod_status);
        if let Some(st) = &pod_st {
            if !matches!(st, Status::Pending) {
                return Ok(st.clone());
            }
        }
        let succeeded = job
            .pointer("/status/succeeded")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if succeeded > 0 {
            return Ok(Status::Succeeded);
        }
        if let Some(st) = pod_st {
            return Ok(st);
        }
        if let Some(cond) = job
            .pointer("/status/conditions")
            .and_then(|v| v.as_array())
            .and_then(|a| a.iter().find(|c| {
                c["status"] == "True" && matches!(c["type"].as_str(), Some("Failed" | "Complete"))
            }))
        {
            if cond.get("type").and_then(|v| v.as_str()) == Some("Failed") {
                return Ok(job_failed_reason(cond));
            }
            if cond.get("type").and_then(|v| v.as_str()) == Some("Complete") {
                return Ok(Status::Succeeded);
            }
        }
        Ok(Status::Pending)
    }

    pub async fn logs(
        &self,
        run_id: &str,
        since_time: Option<&str>,
        since_lines: Option<usize>,
    ) -> Result<Vec<LogLine>> {
        let pod = match self.pod(run_id).await? {
            Some(p) => p,
            None => return Ok(vec![]),
        };
        let pod_name = match pod.pointer("/metadata/name").and_then(|v| v.as_str()) {
            Some(n) => n,
            None => return Ok(vec![]),
        };
        let mut path = format!(
            "/api/v1/namespaces/{}/pods/{}/log?container=agent&timestamps=true",
            self.config.namespace,
            pod_name
        );
        if let Some(t) = since_time {
            path.push_str(&format!("&sinceTime={}", urlencode(t)));
        }
        let (code, text) = self.request(reqwest::Method::GET, &path, None).await?;
        if code == 404 || code == 400 {
            return Ok(vec![]);
        }
        if code != 200 {
            return Err(Error::new(format!("logs failed: HTTP {code}: {text}")));
        }
        let mut lines = parse_logs(&text);
        if let Some(n) = since_lines {
            if n >= lines.len() {
                lines.clear();
            } else {
                lines.drain(..n);
            }
        }
        Ok(lines)
    }

    pub async fn delete(&self, run_id: &str) -> Result<()> {
        let path = format!(
            "/apis/batch/v1/namespaces/{}/jobs/{}?propagationPolicy=Background",
            self.config.namespace,
            Self::job_name(run_id)
        );
        let (code, text) = self.request(reqwest::Method::DELETE, &path, None).await?;
        if !(code == 200 || code == 202 || code == 404) {
            return Err(Error::new(format!("delete failed: HTTP {code}: {text}")));
        }
        for pod in self.pods(run_id).await? {
            let Some(name) = pod.pointer("/metadata/name").and_then(|v| v.as_str()) else {
                continue;
            };
            let pod_path = format!(
                "/api/v1/namespaces/{}/pods/{}",
                self.config.namespace, name
            );
            let (pcode, ptext) = self.request(reqwest::Method::DELETE, &pod_path, None).await?;
            if !(pcode == 200 || pcode == 202 || pcode == 404) {
                return Err(Error::new(format!("pod delete failed: HTTP {pcode}: {ptext}")));
            }
        }
        Ok(())
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn parse_logs(text: &str) -> Vec<LogLine> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|raw| match raw.split_once(' ') {
            Some((ts, rest))
                if ts.contains('T') && (ts.ends_with('Z') || ts.contains('+')) =>
            {
                LogLine {
                    timestamp: ts.to_string(),
                    line: rest.to_string(),
                }
            }
            _ => LogLine {
                timestamp: String::new(),
                line: raw.to_string(),
            },
        })
        .collect()
}

fn pod_status(pod: &Value) -> Status {
    if pod.pointer("/status/phase").and_then(|v| v.as_str()) == Some("Succeeded") {
        return Status::Succeeded;
    }
    if let Some(reason) = pod.pointer("/status/reason").and_then(|v| v.as_str()) {
        if matches!(reason, "Evicted" | "NodeLost") {
            return Status::Failed("evicted".into());
        }
        if reason == "DeadlineExceeded" {
            return Status::Failed("timed out".into());
        }
    }
    if let Some(msg) = pod.pointer("/status/message").and_then(|v| v.as_str()) {
        let low = msg.to_lowercase();
        if low.contains("evict") {
            return Status::Failed("evicted".into());
        }
        if low.contains("deadline") {
            return Status::Failed("timed out".into());
        }
        if low.contains("oom") || low.contains("out of memory") {
            return Status::Failed("out of memory".into());
        }
    }
    let statuses = pod
        .pointer("/status/containerStatuses")
        .and_then(|v| v.as_array())
        .or_else(|| {
            pod.pointer("/status/initContainerStatuses")
                .and_then(|v| v.as_array())
        });
    if let Some(list) = statuses {
        for cs in list {
            if let Some(term) = cs.pointer("/state/terminated") {
                let reason = term.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                let exit = term.get("exitCode").and_then(|v| v.as_i64()).unwrap_or(1);
                if reason == "OOMKilled" {
                    return Status::Failed("out of memory".into());
                }
                if reason == "DeadlineExceeded" {
                    return Status::Failed("timed out".into());
                }
                if reason == "Evicted" {
                    return Status::Failed("evicted".into());
                }
                if reason == "Completed" || exit == 0 {
                    return Status::Succeeded;
                }
                return Status::Failed("crashed".into());
            }
            if let Some(waiting) = cs.pointer("/state/waiting") {
                let reason = waiting.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                match reason {
                    "ErrImagePull" | "ImagePullBackOff" | "InvalidImageName" | "ErrImageNeverPull"
                    | "ImageInspectError" => {
                        return Status::Failed("image could not start".into());
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(list) = pod
        .pointer("/status/containerStatuses")
        .and_then(|v| v.as_array())
    {
        for cs in list {
            if let Some(reason) = cs.pointer("/state/running") {
                let _ = reason;
                return Status::Running;
            }
        }
    }
    match pod.pointer("/status/phase").and_then(|v| v.as_str()) {
        Some("Running") => Status::Running,
        Some("Failed") => {
            let reason = pod
                .pointer("/status/reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let plain = match reason {
                "Evicted" => "evicted",
                "DeadlineExceeded" => "timed out",
                "OOMKilled" => "out of memory",
                _ => "crashed",
            };
            Status::Failed(plain.into())
        }
        _ => Status::Pending,
    }
}

fn job_failed_reason(cond: &Value) -> Status {
    let reason = cond.get("reason").and_then(|v| v.as_str()).unwrap_or("");
    let msg = cond.get("message").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let plain = match reason {
        "DeadlineExceeded" => "timed out",
        "BackoffLimitExceeded" | "FailedIndexes" => "crashed",
        _ => {
            if msg.contains("deadline") {
                "timed out"
            } else if msg.contains("oom") || msg.contains("out of memory") {
                "out of memory"
            } else if msg.contains("image") {
                "image could not start"
            } else {
                "crashed"
            }
        }
    };
    Status::Failed(plain.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone)]
    struct Req {
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl Req {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    struct Server {
        base: String,
        reqs: Arc<Mutex<Vec<Req>>>,
    }

    impl Server {
        async fn start(
            handler: impl Fn(&Req) -> (u16, String) + Send + Sync + 'static,
        ) -> Server {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let reqs = Arc::new(Mutex::new(Vec::new()));
            let reqs2 = reqs.clone();
            let handler = Arc::new(handler);
            tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else { break };
                    let reqs = reqs2.clone();
                    let handler = handler.clone();
                    tokio::spawn(async move {
                        use tokio::io::{AsyncReadExt, AsyncWriteExt};
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 4096];
                        let header_end;
                        loop {
                            let n = sock.read(&mut tmp).await.unwrap_or_zero();
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = pos + 4;
                                break;
                            }
                        }
                        let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                        let mut lines = head.split("\r\n");
                        let first = lines.next().unwrap_or("");
                        let mut parts = first.split_whitespace();
                        let method = parts.next().unwrap_or("").to_string();
                        let target = parts.next().unwrap_or("").to_string();
                        let mut headers = Vec::new();
                        let mut content_len = 0usize;
                        for line in lines {
                            if let Some((k, v)) = line.split_once(':') {
                                let k = k.trim().to_string();
                                let v = v.trim().to_string();
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.parse().unwrap_or(0);
                                }
                                headers.push((k, v));
                            }
                        }
                        while buf.len() < header_end + content_len {
                            let n = sock.read(&mut tmp).await.unwrap_or_zero();
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                        }
                        let body = String::from_utf8_lossy(
                            &buf[header_end..buf.len().min(header_end + content_len)],
                        )
                        .to_string();
                        let req = Req { method, target, headers, body };
                        reqs.lock().unwrap().push(req.clone());
                        let (code, resp_body) = handler(&req);
                        let resp = format!(
                            "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.shutdown().await;
                    });
                }
            });
            Server {
                base: format!("http://{addr}"),
                reqs,
            }
        }
    }

    trait UnwrapOrZero {
        fn unwrap_or_zero(self) -> usize;
    }
    impl<T> UnwrapOrZero for std::result::Result<T, std::io::Error>
    where
        T: Into<usize>,
    {
        fn unwrap_or_zero(self) -> usize {
            self.map(Into::into).unwrap_or(0)
        }
    }

    fn cfg() -> Config {
        Config {
            namespace: "factory".into(),
            agent_image: "registry/factory:v1".into(),
            pvc_name: "data-pvc".into(),
            limits: Limits { cpu: "2".into(), memory: "2Gi".into() },
        }
    }

    fn pod_json(name: &str, pod_status_obj: Value) -> Value {
        json!({
            "metadata": {"name": name, "creationTimestamp": "2026-01-01T00:00:00Z"},
            "status": pod_status_obj,
        })
    }

    fn job_ok() -> Value {
        json!({"metadata": {"name": "agent-r1"}, "status": {"active": 1}})
    }

    #[tokio::test]
    async fn start_job_payload_and_idempotent() {
        let srv = Server::start(|r| {
            if r.method == "POST" { (409, "{}".into()) } else { (200, "{}".into()) }
        })
        .await;
        let kube = Kube::with_base_url(&srv.base, cfg()).unwrap();
        kube.start_job("run42", "tok-secret", true, 1800).await.unwrap();
        let reqs = srv.reqs.lock().unwrap().clone();
        assert_eq!(reqs.len(), 1);
        let r = &reqs[0];
        assert_eq!(r.method, "POST");
        assert_eq!(r.target, "/apis/batch/v1/namespaces/factory/jobs");
        let body: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(body["metadata"]["name"], "agent-run42");
        assert_eq!(body["metadata"]["labels"]["app"], "agent");
        assert_eq!(body["metadata"]["labels"]["run"], "run42");
        let spec = &body["spec"];
        assert_eq!(spec["backoffLimit"], 0);
        assert_eq!(spec["activeDeadlineSeconds"], 1800);
        assert_eq!(spec["ttlSecondsAfterFinished"], 3600);
        let ps = &spec["template"]["spec"];
        assert_eq!(ps["restartPolicy"], "Never");
        assert_eq!(ps["automountServiceAccountToken"], false);
        assert_eq!(ps["enableServiceLinks"], false);
        assert_eq!(ps["dnsPolicy"], "None");
        assert_eq!(ps["dnsConfig"]["nameservers"][0], "127.0.0.1");
        assert_eq!(ps["securityContext"]["runAsNonRoot"], true);
        assert_eq!(ps["securityContext"]["runAsUser"], 1000);
        assert_eq!(ps["securityContext"]["runAsGroup"], 1000);
        assert_eq!(ps["securityContext"]["fsGroup"], 1000);
        assert_eq!(ps["securityContext"]["seccompProfile"]["type"], "RuntimeDefault");
        let c = &ps["containers"][0];
        assert_eq!(c["name"], "agent");
        assert_eq!(c["image"], "registry/factory:v1");
        assert_eq!(c["imagePullPolicy"], "IfNotPresent");
        assert_eq!(c["command"][0], "/usr/local/bin/factory");
        assert_eq!(c["command"][1], "agent");
        assert_eq!(c["env"][0]["name"], "MODEL_TOKEN");
        assert_eq!(c["env"][0]["value"], "tok-secret");
        assert_eq!(c["resources"]["requests"]["cpu"], "250m");
        assert_eq!(c["resources"]["requests"]["memory"], "512Mi");
        assert_eq!(c["resources"]["limits"]["cpu"], "2");
        assert_eq!(c["resources"]["limits"]["memory"], "2Gi");
        let sc = &c["securityContext"];
        assert_eq!(sc["readOnlyRootFilesystem"], true);
        assert_eq!(sc["allowPrivilegeEscalation"], false);
        assert_eq!(sc["capabilities"]["drop"][0], "ALL");
        assert_eq!(sc["runAsNonRoot"], true);
        assert_eq!(sc["seccompProfile"]["type"], "RuntimeDefault");
        let mounts = c["volumeMounts"].as_array().unwrap();
        assert!(mounts.iter().any(|m| m["mountPath"] == "/tmp" && m["name"] == "tmp"));
        assert!(mounts.iter().any(|m| m["mountPath"] == "/home/agent"));
        let work = mounts.iter().find(|m| m["mountPath"] == "/work").unwrap();
        assert_eq!(work["subPath"], "runs/run42");
        let vols = ps["volumes"].as_array().unwrap();
        assert!(vols.iter().any(|v| v["name"] == "work" && v["persistentVolumeClaim"]["claimName"] == "data-pvc"));
    }

    #[test]
    fn agent_mounts_only_the_selected_release_read_only() {
        let mut kube = Kube::with_base_url("http://127.0.0.1:1", cfg()).unwrap();
        kube.release = Some("a".repeat(64));
        let job = kube.job_spec("42", "test", false, 60);
        let mounts = job.pointer("/spec/template/spec/containers/0/volumeMounts").unwrap().as_array().unwrap();
        let binary = mounts.iter().find(|v| v["mountPath"] == "/usr/local/bin/factory").unwrap();
        assert_eq!(binary["readOnly"], true);
        assert_eq!(binary["subPath"], format!("releases/{}", "a".repeat(64)));
    }

    #[test]
    fn long_jobs_allow_active_steps_until_the_remaining_deadline() {
        let kube = Kube::with_base_url("http://127.0.0.1:1", cfg()).unwrap();
        let job = kube.job_spec("42", "test", false, 14401);
        assert_eq!(job["spec"]["activeDeadlineSeconds"], 14401);
        let env = job["spec"]["template"]["spec"]["containers"][0]["env"].as_array().unwrap();
        for name in ["TF_AGENT_OPENCODE_TIMEOUT_MS", "TF_AGENT_TEST_TIMEOUT_MS"] {
            assert!(env.iter().any(|e| e["name"] == name && e["value"] == "14401000"));
        }
    }

    async fn status_with(job: Option<Value>, pod: Option<Value>) -> Status {
        let srv = Server::start(move |r| {
            if r.target.contains("/jobs/") {
                match &job {
                    Some(j) => (200, j.to_string()),
                    None => (404, "{}".into()),
                }
            } else if r.target.contains("/pods") {
                let items = match &pod {
                    Some(p) => vec![p.clone()],
                    None => vec![],
                };
                (200, json!({"items": items}).to_string())
            } else {
                (404, "{}".into())
            }
        })
        .await;
        let kube = Kube::with_base_url(&srv.base, cfg()).unwrap();
        kube.status("r1").await.unwrap()
    }

    #[tokio::test]
    async fn deleted_pod_with_interim_condition_is_recoverable() {
        let job = json!({"status":{"conditions":[
            {"type":"FailureTarget","status":"True","reason":"BackoffLimitExceeded"},
            {"type":"Failed","status":"True","reason":"BackoffLimitExceeded"}
        ]}});
        assert_eq!(status_with(Some(job), None).await, Status::Failed("crashed".into()));
    }

    #[tokio::test]
    async fn statuses() {
        assert_eq!(status_with(None, None).await, Status::Missing);
        assert_eq!(status_with(Some(job_ok()), None).await, Status::Pending);
        let pending = pod_json("agent-r1-x", json!({"phase": "Pending", "containerStatuses": [{"state": {"waiting": {"reason": "ContainerCreating"}}}]}));
        assert_eq!(status_with(Some(job_ok()), Some(pending)).await, Status::Pending);
        let running = pod_json("agent-r1-x", json!({"phase": "Running", "containerStatuses": [{"state": {"running": {}}}]}));
        assert_eq!(status_with(Some(job_ok()), Some(running)).await, Status::Running);
        let done = pod_json("agent-r1-x", json!({"phase": "Succeeded", "containerStatuses": [{"state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}]}));
        assert_eq!(status_with(Some(job_ok()), Some(done)).await, Status::Succeeded);
        let oom = pod_json("agent-r1-x", json!({"phase": "Failed", "containerStatuses": [{"state": {"terminated": {"exitCode": 137, "reason": "OOMKilled"}}}]}));
        assert_eq!(status_with(Some(job_ok()), Some(oom)).await, Status::Failed("out of memory".into()));
        let img = pod_json("agent-r1-x", json!({"phase": "Pending", "containerStatuses": [{"state": {"waiting": {"reason": "ImagePullBackOff"}}}]}));
        assert_eq!(status_with(Some(job_ok()), Some(img)).await, Status::Failed("image could not start".into()));
        let evicted = pod_json("agent-r1-x", json!({"phase": "Failed", "reason": "Evicted", "message": "low memory"}));
        assert_eq!(status_with(Some(job_ok()), Some(evicted)).await, Status::Failed("evicted".into()));
        let lost = pod_json("agent-r1-x", json!({"phase": "Unknown", "reason": "NodeLost"}));
        assert_eq!(status_with(Some(job_ok()), Some(lost)).await, Status::Failed("evicted".into()));
        let crashed = pod_json("agent-r1-x", json!({"phase": "Failed", "containerStatuses": [{"state": {"terminated": {"exitCode": 1, "reason": "Error"}}}]}));
        assert_eq!(status_with(Some(job_ok()), Some(crashed)).await, Status::Failed("crashed".into()));
        let deadline_job = json!({"metadata": {}, "status": {"conditions": [{"type": "Failed", "status": "True", "reason": "DeadlineExceeded"}]}});
        assert_eq!(status_with(Some(deadline_job), None).await, Status::Failed("timed out".into()));
    }

    #[tokio::test]
    async fn logs_parse_and_paging() {
        let srv = Server::start(|r| {
            if r.target.contains("/pods/agent-r1-x/log") {
                (200, "2026-01-01T00:00:01.123456789Z {\"type\":\"stage\"}\n2026-01-01T00:00:02Z hello world\n".into())
            } else if r.target.contains("/pods") {
                (200, json!({"items": [pod_json("agent-r1-x", json!({"phase": "Running"}))]}).to_string())
            } else {
                (404, "{}".into())
            }
        })
        .await;
        let kube = Kube::with_base_url(&srv.base, cfg()).unwrap();
        let lines = kube.logs("r1", Some("2026-01-01T00:00:00Z"), None).await.unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].timestamp, "2026-01-01T00:00:01.123456789Z");
        assert_eq!(lines[0].line, "{\"type\":\"stage\"}");
        assert_eq!(lines[1].timestamp, "2026-01-01T00:00:02Z");
        assert_eq!(lines[1].line, "hello world");
        let lines = kube.logs("r1", None, Some(1)).await.unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line, "hello world");
        let reqs = srv.reqs.lock().unwrap().clone();
        assert!(reqs.iter().any(|r| r.target.contains("timestamps=true") && r.target.contains("sinceTime=2026-01-01T00%3A00%3A00Z")));
    }

    #[tokio::test]
    async fn delete_background_and_token_reread() {
        let token_file = std::env::temp_dir().join(format!("tf-kube-token-{}", std::process::id()));
        std::fs::write(&token_file, "tok1").unwrap();
        let srv = Server::start(|r| {
            if r.method == "DELETE" { (200, "{}".into()) } else { (404, "{}".into()) }
        })
        .await;
        let kube = Kube::with_base_url(&srv.base, cfg()).unwrap().with_token_file(&token_file);
        kube.delete("r9").await.unwrap();
        let reqs = srv.reqs.lock().unwrap().clone();
        assert_eq!(reqs[0].method, "DELETE");
        assert_eq!(reqs[0].target, "/apis/batch/v1/namespaces/factory/jobs/agent-r9?propagationPolicy=Background");
        assert_eq!(reqs[0].header("authorization"), Some("Bearer tok1"));
        std::fs::write(&token_file, "tok2").unwrap();
        let _ = kube.logs("r9", None, None).await.unwrap();
        let reqs = srv.reqs.lock().unwrap().clone();
        assert_eq!(reqs.last().unwrap().header("authorization"), Some("Bearer tok2"));
        let _ = std::fs::remove_file(&token_file);
    }
}
