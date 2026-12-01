use std::{io, net::IpAddr};

/// Read the system resolver endpoint for the unprivileged local proxy.
pub fn system_dns_servers() -> io::Result<Vec<String>> {
    let source = std::fs::read_to_string("/etc/resolv.conf")?;
    let servers = resolv_conf_nameservers(&source);
    if servers.is_empty() {
        return Err(io::Error::other("no usable nameserver in /etc/resolv.conf"));
    }
    Ok(servers)
}

fn resolv_conf_nameservers(source: &str) -> Vec<String> {
    let mut servers = Vec::new();
    for line in source.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some("nameserver")
            && let Some(server) = words.next().and_then(|value| value.parse::<IpAddr>().ok())
            && !server.is_unspecified()
            && !servers.contains(&server.to_string())
        {
            servers.push(server.to_string());
        }
    }
    servers
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_resolver_order_and_accepts_dual_stack() {
        let config = "# nameserver 1.1.1.1
 nameserver 127.0.0.53
 nameserver ::
 nameserver 2001:db8::53 # comment
 nameserver 127.0.0.53
";
        assert_eq!(
            super::resolv_conf_nameservers(config),
            ["127.0.0.53", "2001:db8::53"],
        );
    }
}

pub mod tunnel;

/// Read runtime capabilities without changing system or user configuration.
pub async fn environment() -> serde_json::Value {
    async fn output(program: &str, args: &[&str]) -> Option<String> {
        let mut command = tokio::process::Command::new(program);
        command.args(args).kill_on_drop(true);
        let output = tokio::time::timeout(std::time::Duration::from_secs(2), command.output())
            .await
            .ok()?
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }
    let release = std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default();
    let field = |key| {
        release
            .lines()
            .filter_map(|line| line.split_once('='))
            .find_map(|(name, value)| (name == key).then(|| value.trim_matches('"')))
    };
    let (kernel, nft, network_manager, resolved) = tokio::join!(
        output("uname", &["-r"]),
        output("nft", &["--version"]),
        output("systemctl", &["is-active", "NetworkManager.service"]),
        output("systemctl", &["is-active", "systemd-resolved.service"]),
    );
    serde_json::json!({
        "distribution": field("ID"),
        "distribution_version": field("VERSION_ID").or_else(|| field("BUILD_ID")),
        "architecture": std::env::consts::ARCH,
        "kernel": kernel,
        "systemd": std::path::Path::new("/run/systemd/system").is_dir(),
        "network_manager_active": network_manager.as_deref() == Some("active"),
        "systemd_resolved_active": resolved.as_deref() == Some("active"),
        "resolv_conf": std::fs::canonicalize("/etc/resolv.conf").ok(),
        "nftables": nft,
        "tun_present": std::path::Path::new("/dev/net/tun").exists(),
    })
}

pub async fn public_addresses() -> Result<serde_json::Value, reqwest::Error> {
    async fn read(client: &reqwest::Client, url: &str, ipv4: bool) -> Option<IpAddr> {
        let mut response = client.get(url).send().await.ok()?.error_for_status().ok()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 64 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let address: IpAddr = std::str::from_utf8(&bytes).ok()?.trim().parse().ok()?;
        (address.is_ipv4() == ipv4).then_some(address)
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(5))
        .build()?;
    let (ipv4, ipv6) = tokio::join!(
        read(&client, "https://api.ipify.org", true),
        read(&client, "https://api6.ipify.org", false),
    );
    Ok(serde_json::json!({"ipv4": ipv4, "ipv6": ipv6}))
}
