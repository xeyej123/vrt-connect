//! Auto Server Select: subscription nodes named "Авто/Auto/Самый быстрый/…"
//! act as client-side selectors. Before connecting, VRT probes TCP latency of
//! the same-subscription candidates (scoped by country when the node name says
//! one) and starts the tunnel on the fastest reachable server. Every real
//! measurement; no synthetic numbers, and the original node stays the fallback.

use std::time::Duration;

use vrt_protocols::ServerProfile;

/// Candidate probing cap for selector nodes with a whole-subscription scope.
pub const MAX_CANDIDATES: usize = 48;
/// Per-candidate TCP connect timeout for the selector probe pass.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// True when the panel marks this node as an auto-selector. Matching is on
/// whole words, so "Budapest" or "Австрия" never qualify.
pub fn is_auto_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    let mut words = lower
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty());
    while let Some(word) = words.next() {
        match word {
            "авто" | "auto" | "быстрый" | "fastest" | "best" => return true,
            "самый" => {
                if matches!(words.next(), Some("быстрый")) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Country part of a scoped selector name, e.g. "… LTE Авто - Нидерланды #2"
/// yields "Нидерланды". Selector words ("самый быстрый", "auto") are not regions.
pub fn region_hint(name: &str) -> Option<String> {
    let tail = name.rsplit(['-', '|', '·', '/', '>']).next()?.trim();
    let tail = tail
        .split('#')
        .next()?
        .trim_matches(|ch: char| !ch.is_alphanumeric() && !ch.is_whitespace())
        .trim()
        .to_lowercase();
    (!tail.is_empty()
        && !tail.chars().all(|ch| ch.is_ascii_digit())
        && !is_auto_name(&tail)
        && !tail.contains("авто")
        && !tail.contains("auto")
        && !tail.contains("быстр"))
    .then_some(tail)
}

fn dedup(profiles: &mut Vec<ServerProfile>) {
    let mut seen: Vec<String> = Vec::new();
    profiles.retain(|profile| {
        if seen.contains(&profile.name) {
            return false;
        }
        seen.push(profile.name.clone());
        true
    });
}

/// Reachable-then-faster ordering helper kept out of the TUI for testing.
/// Servers whose address is empty can never be probed.
fn probeable(profile: &ServerProfile) -> bool {
    !profile.address.is_empty() && profile.port != 0
}

/// Selector candidates: real servers of the same subscription. With a region
/// hint ("… - Нидерланды") only that region is considered; if the hint matches
/// nothing, the whole subscription is used. The selector node itself is always
/// probed last as the fallback option. Capped at [`MAX_CANDIDATES`] siblings.
pub fn candidates(selected: &ServerProfile, all: &[ServerProfile]) -> Vec<ServerProfile> {
    if !is_auto_name(&selected.name) {
        return Vec::new();
    }
    let Some(subscription) = selected.subscription_id.as_ref() else {
        return Vec::new();
    };
    let in_sub: Vec<&ServerProfile> = all
        .iter()
        .filter(|profile| {
            profile.subscription_id.as_ref() == Some(subscription)
                && profile.dedup_key() != selected.dedup_key()
                && probeable(profile)
        })
        .collect();
    let region = region_hint(&selected.name);
    let mut scoped: Vec<ServerProfile> = match region.as_deref() {
        Some(region) => in_sub
            .iter()
            .filter(|profile| profile.name.to_lowercase().contains(region))
            .map(|profile| (*profile).clone())
            .collect(),
        None => Vec::new(),
    };
    if scoped.is_empty() {
        scoped = in_sub.into_iter().cloned().collect();
    }
    scoped.retain(|profile| !is_auto_name(&profile.name));
    if scoped.len() > MAX_CANDIDATES {
        scoped.truncate(MAX_CANDIDATES);
    }
    dedup(&mut scoped);
    if probeable(selected) {
        scoped.push(selected.clone());
    }
    scoped
}

/// Measure TCP latency of every candidate concurrently (bounded) and return
/// the fastest one with its latency. `None` only when nothing answered, in
/// which case the caller keeps the original node.
pub async fn pick_fastest(
    candidates: &[ServerProfile],
    concurrency: usize,
    timeout: Duration,
) -> Option<(ServerProfile, Duration)> {
    let concurrency = concurrency.clamp(1, 16);
    let mut best: Option<(ServerProfile, Duration)> = None;
    for chunk in candidates.chunks(concurrency) {
        let mut set = tokio::task::JoinSet::new();
        for profile in chunk {
            let profile = profile.clone();
            set.spawn(async move {
                let elapsed =
                    crate::latency::probe_tcp(&profile.address, profile.port, timeout).await;
                (profile, elapsed)
            });
        }
        while let Some(result) = set.join_next().await {
            if let Ok((profile, Some(elapsed))) = result
                && best.as_ref().is_none_or(|(_, best)| elapsed < *best)
            {
                best = Some((profile, elapsed));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use vrt_protocols::uri::parse_uri;

    fn profile(name: &str, address: &str, port: u16, subscription: Option<&str>) -> ServerProfile {
        let mut p =
            parse_uri(&format!("socks://{address}:{port}#{name}")).expect("test uri parses");
        p.name = name.into();
        p.subscription_id = subscription.map(str::to_owned);
        p
    }

    #[test]
    fn selector_words_match_whole_words_only() {
        assert!(is_auto_name("🇪🇺 Авто | Самый быстрый"));
        assert!(is_auto_name("🇳🇱 ⚡️ ⭐️ LTE Авто - Нидерланды"));
        assert!(is_auto_name("AUTO"));
        assert!(is_auto_name("Fastest EU"));
        assert!(!is_auto_name("🇭🇺 Budapest #2"));
        assert!(!is_auto_name("🇦🇹 Австрия - Вена"));
        assert!(!is_auto_name("Нидерланды #3"));
        assert!(!is_auto_name("Автобус-тур"));
    }

    #[test]
    fn region_comes_after_the_separator_and_ignores_selectors() {
        assert_eq!(
            region_hint("LTE Авто - Нидерланды").as_deref(),
            Some("нидерланды")
        );
        assert_eq!(
            region_hint("Авто - США, Атланта #2").as_deref(),
            Some("сша, атланта")
        );
        assert_eq!(region_hint("Авто | Самый быстрый"), None);
        assert_eq!(region_hint("AUTO"), None);
    }

    #[test]
    fn scoped_selector_offers_only_its_region_and_keeps_itself_as_fallback() {
        let selected = profile("LTE Авто - Нидерланды", "10.0.0.1", 8020, Some("s1"));
        let all = vec![
            selected.clone(),
            profile("Нидерланды #1", "10.0.0.2", 8021, Some("s1")),
            profile("Нидерланды #2", "10.0.0.3", 8022, Some("s1")),
            profile("Германия #1", "10.0.0.4", 8023, Some("s1")),
            profile("LTE Авто - Нидерланды #2", "10.0.0.5", 8024, Some("s1")),
            profile("Нидерланды OTHER-SUB", "10.0.0.6", 8025, Some("s2")),
        ];
        let names: Vec<String> = candidates(&selected, &all)
            .iter()
            .map(|p| p.name.clone())
            .collect();
        assert_eq!(
            names,
            ["Нидерланды #1", "Нидерланды #2", "LTE Авто - Нидерланды"]
        );
    }

    #[test]
    fn whole_subscription_scope_excludes_other_selectors_and_caps() {
        let selected = profile("Авто | Самый быстрый", "10.0.0.1", 8020, Some("s1"));
        let mut all = vec![
            selected.clone(),
            profile("Авто | EU", "10.0.0.9", 8029, Some("s1")),
        ];
        all.extend(
            (0..60).map(|i| profile(&format!("NL-{i:02}"), "127.0.0.1", 9000 + i, Some("s1"))),
        );
        all.push(profile("no subscription", "10.0.0.8", 8028, None));
        let found = candidates(&selected, &all);
        assert_eq!(found.len(), MAX_CANDIDATES + 1);
        assert_eq!(found.last().unwrap().name, "Авто | Самый быстрый");
        assert!(
            found[..MAX_CANDIDATES]
                .iter()
                .all(|p| !is_auto_name(&p.name))
        );
    }

    #[test]
    fn unknown_region_falls_back_to_the_subscription_and_manual_nodes_are_skipped() {
        let selected = profile("Авто - Парагвай", "10.0.0.1", 8020, Some("s1"));
        let all = vec![
            selected.clone(),
            profile("Нидерланды #1", "10.0.0.2", 8021, Some("s1")),
            profile("нельзя без подписки", "10.0.0.3", 8022, None),
        ];
        let names: Vec<String> = candidates(&selected, &all)
            .iter()
            .map(|p| p.name.clone())
            .collect();
        assert_eq!(names, ["Нидерланды #1", "Авто - Парагвай"]);
        assert!(candidates(&all[1], &all).is_empty());
    }

    #[tokio::test]
    async fn pick_fastest_measures_real_sockets_and_fails_closed() {
        // TCP connect succeeds against a listening backlog; no accept needed.
        let live = TcpListener::bind("127.0.0.1:0").unwrap();
        let live_port = live.local_addr().unwrap().port();
        let dead_port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let candidates = vec![
            profile("dead", "127.0.0.1", dead_port, Some("s1")),
            profile("live", "127.0.0.1", live_port, Some("s1")),
        ];
        let (picked, elapsed) = pick_fastest(&candidates, 4, Duration::from_millis(500))
            .await
            .expect("loopback listener answers");
        assert_eq!(picked.name, "live");
        assert!(elapsed < Duration::from_secs(1));
        let none = pick_fastest(
            &[profile("dead", "127.0.0.1", dead_port, Some("s1"))],
            2,
            Duration::from_millis(200),
        )
        .await;
        assert!(none.is_none());
        let _ = live;
    }
}
