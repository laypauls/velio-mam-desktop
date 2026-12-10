//! `Gateway::reload_meta_consent` (T-tmdb-gw-reload-01 ~ 02) — 호스트 단계(`split_enrichment`)가 DB 의 동의 행을 직접 옮긴 뒤 게이트 캐시를 다시 읽는다.
//!
//! 분류: Business rule(DB 행 → 게이트 캐시 반영·철회도 반영) / External(서비스 연결 전 → `false`)

use crate::common::*;
use crate::meta_support::*;

#[test]
fn t_tmdb_gw_reload_01_consent_rows_written_behind_the_gate_apply_after_reload_and_removal_too() {
    // Arrange — 게이트는 부팅 때 읽은 상태(동의 없음). DB 행만 직접 쓴다
    let m = MetaFx::new();
    assert!(!m.svc.gate().has_consent(P));
    m.fx.exec(&format!(
        "INSERT INTO settings (key, value) VALUES ('plugin_meta_consent:{P}', '{{\"v\":1,\"source\":\"tmdb\",\"at\":{T0}}}')"
    ));
    assert!(
        !m.svc.gate().has_consent(P),
        "precondition: the cache is stale until reload"
    );

    // Act 1
    let reloaded = m.fx.gw.reload_meta_consent();

    // Assert 1
    assert!(reloaded);
    assert_eq!(m.svc.gate().consent_at(P), Some(T0));

    // Act 2 — 행을 지우고 다시 읽으면 철회로 반영된다 (캐시는 DB 의 거울이다)
    m.fx.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_meta_consent:{P}'"
    ));
    assert!(m.fx.gw.reload_meta_consent());

    // Assert 2
    assert!(!m.svc.gate().has_consent(P));
}

#[test]
fn t_tmdb_gw_reload_02_without_a_connected_service_it_reports_false_and_changes_nothing() {
    // Arrange — 서비스를 만들었지만 게이트웨이에 연결하지 않았다
    let m = MetaFx::late();

    // Act + Assert
    assert!(!m.fx.gw.reload_meta_consent());
}
