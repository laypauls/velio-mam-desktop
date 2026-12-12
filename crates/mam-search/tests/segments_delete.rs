//! 생성 자막 삭제 뒤 구간 색인 - 실제 SQLite + 임시 디렉터리 Tantivy.
//! 분류: T-seg-del-01 Business rule(삭제 outbox 처리 뒤 장면 0건) / Concurrency(같은 이벤트 재처리 멱등)

use crate::segments_sync::{Env, LATE, add_asset, bump_revision, event, hits};

#[test]
fn t_seg_del_01_deleting_the_transcript_leaves_no_segments_after_sync() {
    // Arrange: 구간 3개 색인 + 다른 자산 1개
    let env = Env::new();
    let id = add_asset(&env.conn, "a.mp4", &["예산 하나", "예산 둘", "예산 셋"]);
    let other = add_asset(&env.conn, "b.mp4", &["예산 보고"]);
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    assert_eq!(hits(&handle, "예산").len(), 4);

    // Act: `ai_store::delete_transcript` 가 한 트랜잭션에 하는 쓰기 (전사 삭제 + revision + outbox upsert)
    let tx = env.conn.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM transcripts WHERE asset_id = ?1", [id as i64])
        .unwrap();
    let rev = bump_revision(&tx, id);
    event(&tx, id, rev);
    tx.commit().unwrap();
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert: 삭제한 자산의 장면은 0건, 다른 자산은 그대로
    assert!(r.error.is_none());
    assert_eq!(hits(&handle, "예산"), vec![(other, 0)]);
    assert_eq!(w.segments().unwrap().num_docs(), 1);

    // 같은 이벤트를 다시 처리해도 그대로 (멱등)
    event(&env.conn, id, rev);
    w.drain(&env.conn, &LATE).unwrap();
    assert_eq!(w.segments().unwrap().num_docs(), 1);
}
