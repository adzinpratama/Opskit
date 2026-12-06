//! Contoh keluaran `GET /requests` dari paket PHP `opskit-laravel` harus terbaca `opskit-core`.

#![allow(clippy::unwrap_used)]

use opskit_core::requests::RequestRecord;

#[test]
fn laravel_requests_fixture_deserializes() {
    let json = include_str!("../../../packages/opskit-laravel/tests/fixtures/requests.json");
    let list: Vec<RequestRecord> = serde_json::from_str(json).unwrap();
    assert!(!list.is_empty());
    assert!(list.iter().any(|r| r.repeated_queries() > 0));
    assert!(list.iter().any(|r| !r.events.is_empty()));
    assert!(
        list.iter()
            .all(|r| r.page.is_some() || r.request_headers.iter().all(|(k, _)| k != "referer"))
    );
    let text = serde_json::to_string(&list).unwrap();
    assert!(text.contains("[disensor]"));
}
