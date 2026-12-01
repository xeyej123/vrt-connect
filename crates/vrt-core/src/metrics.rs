use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::CoreKind;

/// Real traffic counters from the running core. `None` fields mean the data
/// source is unavailable — never substitute synthetic numbers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrafficSnapshot {
    pub upload_total: Option<u64>,
    pub download_total: Option<u64>,
    pub active_connections: Option<usize>,
    pub memory_bytes: Option<u64>,
}

#[derive(Debug)]
pub struct ConnectionSnapshot {
    pub application: Option<String>,
    pub destination: Option<String>,
    pub protocol: Option<String>,
    pub route: Option<String>,
    pub upload: Option<u64>,
    pub download: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    #[error("metrics api unreachable: {0}")]
    Unreachable(String),
    #[error("unexpected metrics response: {0}")]
    BadResponse(String),
}

#[derive(Clone)]
pub struct MetricsClient {
    http: reqwest::Client,
    kind: CoreKind,
    /// Clash API base URL (sing-box) or stats API addr (xray).
    endpoint: String,
    xray_exe: Option<std::path::PathBuf>,
    secret: Option<String>,
}

impl MetricsClient {
    pub fn singbox(clash_port: u16) -> Self {
        Self::singbox_inner(clash_port, None)
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(crate) fn singbox_with_secret(clash_port: u16, secret: String) -> Self {
        Self::singbox_inner(clash_port, Some(secret))
    }

    fn singbox_inner(clash_port: u16, secret: Option<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .no_proxy()
                .build()
                .expect("reqwest client"),
            kind: CoreKind::SingBox,
            endpoint: format!("http://127.0.0.1:{clash_port}"),
            xray_exe: None,
            secret,
        }
    }

    pub fn xray(api_port: u16, xray_exe: std::path::PathBuf) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .no_proxy()
                .build()
                .expect("reqwest client"),
            kind: CoreKind::Xray,
            endpoint: format!("127.0.0.1:{api_port}"),
            xray_exe: Some(xray_exe),
            secret: None,
        }
    }

    pub async fn snapshot(&self) -> Result<TrafficSnapshot, MetricsError> {
        match self.kind {
            CoreKind::SingBox => self.clash_snapshot().await,
            CoreKind::Xray => self.xray_snapshot().await,
        }
    }

    async fn clash_snapshot(&self) -> Result<TrafficSnapshot, MetricsError> {
        self.clash_connections()
            .await
            .map(|value| Self::clash_totals(&value))
    }

    /// One query supplies the dashboard totals and connection rows when supported.
    pub async fn observe(
        &self,
    ) -> Result<(TrafficSnapshot, Option<Vec<ConnectionSnapshot>>), MetricsError> {
        if self.kind == CoreKind::Xray {
            return Ok((self.xray_snapshot().await?, None));
        }
        let value = self.clash_connections().await?;
        let connections = value["connections"].as_array().map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let metadata = entry.get("metadata")?.as_object()?;
                    let field = |key| {
                        metadata
                            .get(key)
                            .and_then(Value::as_str)
                            .filter(|text| !text.is_empty())
                    };
                    let host = field("host").filter(|text| {
                        text.len() <= 253
                            && text
                                .bytes()
                                .all(|ch| ch.is_ascii_alphanumeric() || b".-_".contains(&ch))
                    });
                    let destination = field("destinationIP")
                        .and_then(|text| text.parse::<std::net::IpAddr>().ok());
                    let port = metadata.get("destinationPort").and_then(|port| {
                        port.as_u64()
                            .and_then(|n| u16::try_from(n).ok())
                            .or_else(|| port.as_str()?.parse::<u16>().ok())
                    });
                    let target = if let Some(host) = host {
                        Some(port.map_or_else(|| host.into(), |port| format!("{host}:{port}")))
                    } else {
                        destination.map(|ip| {
                            port.map_or_else(
                                || ip.to_string(),
                                |p| std::net::SocketAddr::new(ip, p).to_string(),
                            )
                        })
                    };
                    let application = field("processPath")
                        .or_else(|| field("process"))
                        .and_then(|path| path.rsplit(['/', '\\']).next())
                        .map(str::to_owned);
                    let protocol = field("network")
                        .filter(|value| matches!(*value, "tcp" | "udp" | "icmp"))
                        .map(str::to_owned);
                    let route = entry["chains"]
                        .as_array()
                        .map(|chains| {
                            chains
                                .iter()
                                .filter_map(Value::as_str)
                                .filter(|tag| matches!(*tag, "direct" | "proxy"))
                                .collect::<Vec<_>>()
                                .join(" / ")
                        })
                        .filter(|route| !route.is_empty());
                    Some(ConnectionSnapshot {
                        application,
                        destination: target,
                        protocol,
                        route,
                        upload: entry["upload"].as_u64(),
                        download: entry["download"].as_u64(),
                    })
                })
                .collect()
        });
        Ok((Self::clash_totals(&value), connections))
    }

    async fn clash_connections(&self) -> Result<Value, MetricsError> {
        let url = format!("{}/connections", self.endpoint);
        let mut request = self.http.get(&url);
        if let Some(secret) = &self.secret {
            request = request.bearer_auth(secret);
        }
        let resp = request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| MetricsError::Unreachable(e.to_string()))?;
        resp.json()
            .await
            .map_err(|e| MetricsError::BadResponse(e.to_string()))
    }

    fn clash_totals(v: &Value) -> TrafficSnapshot {
        TrafficSnapshot {
            upload_total: v.get("uploadTotal").and_then(Value::as_u64),
            download_total: v.get("downloadTotal").and_then(Value::as_u64),
            active_connections: v.get("connections").and_then(Value::as_array).map(Vec::len),
            memory_bytes: v.get("memory").and_then(Value::as_u64),
        }
    }

    async fn xray_snapshot(&self) -> Result<TrafficSnapshot, MetricsError> {
        let exe = self
            .xray_exe
            .as_ref()
            .ok_or_else(|| MetricsError::Unreachable("xray exe path unknown".into()))?;
        let mut command = tokio::process::Command::new(exe);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
            .args([
                "api",
                "statsquery",
                &format!("--server={}", self.endpoint),
                "-pattern",
                "inbound>>>",
            ])
            .current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(3), command.output())
            .await
            .map_err(|_| MetricsError::Unreachable("stats query timed out".into()))?
            .map_err(|e| MetricsError::Unreachable(e.to_string()))?;
        if !out.status.success() {
            return Err(MetricsError::Unreachable(format!(
                "stats query exited with {}",
                out.status
            )));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        // CLI prints a banner line before JSON on some builds; find first '{'.
        let json_start = text
            .find('{')
            .ok_or_else(|| MetricsError::BadResponse("no json in statsquery output".into()))?;
        let v: Value = serde_json::from_str(&text[json_start..])
            .map_err(|e| MetricsError::BadResponse(e.to_string()))?;
        let mut up: Option<u64> = None;
        let mut down: Option<u64> = None;
        if let Some(stats) = v.get("stat").and_then(Value::as_array) {
            for s in stats {
                let name = s.get("name").and_then(Value::as_str).unwrap_or("");
                // Inbound counters describe traffic between local applications
                // and the proxy. The stats API's own inbound is control traffic,
                // not user traffic, and must not be added to the totals.
                if name.contains(">>>api-in>>>") {
                    continue;
                }
                let val = s
                    .get("value")
                    .and_then(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok()));
                if let Some(val) = val {
                    if name.ends_with(">>>uplink") {
                        up = Some(up.unwrap_or_default().saturating_add(val));
                    } else if name.ends_with(">>>downlink") {
                        down = Some(down.unwrap_or_default().saturating_add(val));
                    }
                }
            }
        }
        Ok(TrafficSnapshot {
            upload_total: up,
            download_total: down,
            active_connections: None, // Xray stats API exposes no connection list
            memory_bytes: None,
        })
    }
}

/// Per-second rates derived from two snapshots. Returns None when either
/// side lacks data — the UI must render N/A, not zero.
pub fn rates(
    prev: &TrafficSnapshot,
    cur: &TrafficSnapshot,
    elapsed: Duration,
) -> (Option<f64>, Option<f64>) {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.0 {
        return (None, None);
    }
    let rate = |a: Option<u64>, b: Option<u64>| -> Option<f64> {
        let (a, b) = (a?, b?);
        // Counter reset (core restart) yields negative delta — treat as unavailable.
        b.checked_sub(a).map(|d| d as f64 / secs)
    };
    (
        rate(prev.upload_total, cur.upload_total),
        rate(prev.download_total, cur.download_total),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_require_both_snapshots() {
        let a = TrafficSnapshot {
            upload_total: Some(100),
            download_total: Some(200),
            ..Default::default()
        };
        let b = TrafficSnapshot {
            upload_total: Some(300),
            download_total: Some(600),
            ..Default::default()
        };
        let (up, down) = rates(&a, &b, Duration::from_secs(2));
        assert_eq!(up, Some(100.0));
        assert_eq!(down, Some(200.0));
        let (up, _) = rates(&TrafficSnapshot::default(), &b, Duration::from_secs(1));
        assert_eq!(up, None);
    }

    #[test]
    fn counter_reset_yields_none() {
        let a = TrafficSnapshot {
            upload_total: Some(500),
            ..Default::default()
        };
        let b = TrafficSnapshot {
            upload_total: Some(10),
            ..Default::default()
        };
        let (up, _) = rates(&a, &b, Duration::from_secs(1));
        assert_eq!(up, None);
    }

    #[tokio::test]
    async fn unreachable_api_is_error_not_fake_data() {
        let c = MetricsClient::singbox(1);
        assert!(c.snapshot().await.is_err());
    }
}
