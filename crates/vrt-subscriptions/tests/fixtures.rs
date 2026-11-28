use vrt_subscriptions::import_body;

fn fixture(name: &str) -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/").to_string() + name;
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

#[test]
fn uri_list_fixture() {
    let out = import_body(&fixture("uri-list.txt")).unwrap();
    assert_eq!(out.servers.len(), 6);
    assert!(out.rejected.is_empty());
}

#[test]
fn base64_fixture() {
    let out = import_body(&fixture("uri-list-b64.txt")).unwrap();
    assert_eq!(out.servers.len(), 6);
}

#[test]
fn vmess_fixture() {
    let out = import_body(&fixture("vmess-uri.txt")).unwrap();
    assert_eq!(out.servers.len(), 1);
    assert_eq!(out.servers[0].name, "PL VMess");
}

#[test]
fn clash_fixture() {
    let out = import_body(&fixture("clash.yaml")).unwrap();
    assert_eq!(out.servers.len(), 4);
}

#[test]
fn xray_fixture() {
    let out = import_body(&fixture("xray-config.json")).unwrap();
    assert_eq!(out.servers.len(), 1);
    assert_eq!(out.profile_title.as_deref(), Some("Test Xray Subscription"));
}

#[test]
fn singbox_fixture() {
    let out = import_body(&fixture("singbox-config.json")).unwrap();
    assert_eq!(out.servers.len(), 2);
}
