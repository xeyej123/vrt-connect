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

/// How the winner of an auto selection was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// HTTP/HTTPS latency through the isolated proxy, measured in this pass.
    ProxyMeasured,
    /// Proxy latency reused from a check that is still inside its lifetime.
    ProxyCached,
    /// No proxy latency was available at all: ranked by TCP connect time only.
    TcpFallback,
}

/// Chosen node plus the measurement the choice is based on.
pub struct Selection {
    pub profile: ServerProfile,
    pub latency: u64,
    pub basis: Basis,
}

/// Pick the fastest reachable candidate by proxy latency.
///
/// Fresh cached proxy results are reused, missing ones are measured through the
/// isolated probe core. TCP connect time is used only when no proxy latency
/// exists for any candidate, and that case is reported as `Basis::TcpFallback`
/// so the UI never presents a TCP ping as a proxy result.
pub async fn select(
    candidates: &[ServerProfile],
    prober: &crate::probe::Prober,
    cache: &mut crate::probe::ProbeCache,
    timeout: Duration,
) -> Option<Selection> {
    if candidates.is_empty() {
        return None;
    }
    let ttl = prober.config.cache_ttl;
    let missing: Vec<ServerProfile> = candidates
        .iter()
        .filter(|profile| {
            !cache
                .get(&profile.dedup_key())
                .is_some_and(|result| result.proxy_fresh(ttl))
        })
        .cloned()
        .collect();
    let report = if missing.is_empty() {
        crate::probe::Report::default()
    } else {
        prober.run(&missing).await
    };
    cache.merge_report(&report);

    let mut best: Option<Selection> = None;
    for profile in candidates {
        let Some(result) = cache.get(&profile.dedup_key()) else {
            continue;
        };
        let Some(latency) = result.proxy_ms.filter(|_| result.proxy_fresh(ttl)) else {
            continue;
        };
        let just_measured = report
            .results
            .get(&profile.dedup_key())
            .is_some_and(|entry| entry.proxy_ms.is_some());
        let basis = if just_measured {
            Basis::ProxyMeasured
        } else {
            Basis::ProxyCached
        };
        if best
            .as_ref()
            .is_none_or(|current| latency < current.latency)
        {
            best = Some(Selection {
                profile: profile.clone(),
                latency,
                basis,
            });
        }
    }
    if best.is_some() {
        return best;
    }

    // Nothing answered through a proxy. Rank by TCP only, clearly labelled.
    let concurrency = prober.config.concurrency;
    let mut tcp: Option<Selection> = None;
    for chunk in candidates.chunks(concurrency.max(1)) {
        let mut set = tokio::task::JoinSet::new();
        for profile in chunk {
            let profile = profile.clone();
            set.spawn(async move {
                let elapsed =
                    crate::latency::probe_tcp(&profile.address, profile.port, timeout).await;
                (profile, elapsed)
            });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok((profile, Some(elapsed))) = joined
                && tcp
                    .as_ref()
                    .is_none_or(|current| (elapsed.as_millis() as u64) < current.latency)
            {
                tcp = Some(Selection {
                    profile,
                    latency: elapsed.as_millis() as u64,
                    basis: Basis::TcpFallback,
                });
            }
        }
    }
    tcp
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

    fn cache_storage(tag: &str) -> (vrt_config::Storage, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "vrt-autosel-{}-{}",
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        (vrt_config::Storage::open_at(root.clone()).unwrap(), root)
    }

    fn prober(settings: &vrt_config::AppSettings) -> crate::probe::Prober {
        // No core binaries: the proxy pass reports "no-core" instead of guessing.
        crate::probe::Prober::new(
            None,
            None,
            crate::probe::ProbeConfig::from_settings(settings),
        )
    }

    #[tokio::test]
    async fn auto_selection_uses_the_cached_proxy_latency_and_skips_reprobing() {
        let (storage, root) = cache_storage("cache");
        let settings = vrt_config::AppSettings::default();
        let mut cache = crate::probe::ProbeCache::open(&storage);
        let slow = profile("slow", "127.0.0.1", 9, Some("s1"));
        let fast = profile("fast", "127.0.0.1", 11, Some("s1"));
        cache.record(
            &slow.dedup_key(),
            &crate::probe::ProbeResult {
                proxy_ms: Some(240),
                ..Default::default()
            }
            .stamped(),
        );
        cache.record(
            &fast.dedup_key(),
            &crate::probe::ProbeResult {
                proxy_ms: Some(35),
                ..Default::default()
            }
            .stamped(),
        );
        let selection = select(
            &[slow, fast.clone()],
            &prober(&settings),
            &mut cache,
            Duration::from_millis(300),
        )
        .await
        .expect("cached proxy latency is enough");
        assert_eq!(selection.profile.name, "fast");
        assert_eq!(selection.latency, 35);
        assert_eq!(selection.basis, Basis::ProxyCached);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn without_any_proxy_data_the_choice_is_labelled_a_tcp_fallback() {
        let (storage, root) = cache_storage("tcp");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let live_port = listener.local_addr().unwrap().port();
        let dead_port = {
            let taken = TcpListener::bind("127.0.0.1:0").unwrap();
            taken.local_addr().unwrap().port()
        };
        let settings = vrt_config::AppSettings::default();
        let mut cache = crate::probe::ProbeCache::open(&storage);
        let candidates = vec![
            profile("dead", "127.0.0.1", dead_port, Some("s1")),
            profile("live", "127.0.0.1", live_port, Some("s1")),
        ];
        let selection = select(
            &candidates,
            &prober(&settings),
            &mut cache,
            Duration::from_millis(600),
        )
        .await
        .expect("the listening candidate answers over TCP");
        // The label is the point: this is not a proxy measurement.
        assert_eq!(selection.basis, Basis::TcpFallback);
        assert_eq!(selection.profile.name, "live");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn nothing_answers_means_no_selection_not_a_guess() {
        let (storage, root) = cache_storage("silent");
        let dead_port = {
            let taken = TcpListener::bind("127.0.0.1:0").unwrap();
            taken.local_addr().unwrap().port()
        };
        let settings = vrt_config::AppSettings::default();
        let mut cache = crate::probe::ProbeCache::open(&storage);
        let selection = select(
            &[profile("dead", "127.0.0.1", dead_port, Some("s1"))],
            &prober(&settings),
            &mut cache,
            Duration::from_millis(300),
        )
        .await;
        assert!(selection.is_none());
        assert!(
            select(
                &[],
                &prober(&settings),
                &mut cache,
                Duration::from_millis(300)
            )
            .await
            .is_none()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_stale_proxy_result_is_rechecked_instead_of_reused() {
        let (storage, root) = cache_storage("stale");
        let settings = vrt_config::AppSettings {
            probe_cache_ttl_secs: 30,
            ..Default::default()
        };
        let mut cache = crate::probe::ProbeCache::open(&storage);
        let node = profile("old", "127.0.0.1", 9, Some("s1"));
        cache.record(
            &node.dedup_key(),
            &crate::probe::ProbeResult {
                at: crate::probe::ProbeResult::now() - 120,
                proxy_at: crate::probe::ProbeResult::now() - 120,
                proxy_ms: Some(10),
                ..Default::default()
            },
        );
        // Expired: the node must not win on an old number, and with no core
        // installed there is nothing newer, so TCP fallback decides.
        let selection = select(
            std::slice::from_ref(&node),
            &prober(&settings),
            &mut cache,
            Duration::from_millis(300),
        )
        .await;
        assert!(selection.is_none() || selection.unwrap().basis == Basis::TcpFallback);
        let _ = std::fs::remove_dir_all(&root);
    }
}
