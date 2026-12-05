//! 플러그인별 이미지 용량 — 한도를 넘으면 오래 안 쓴 것(`last_used_at`, `image_id` 순)부터 지운다.
//! 이미지는 파생 데이터라 지워도 필요할 때 다시 받는다 (노드 메타는 `image_id` 를 FK 없이 참조한다).

use rusqlite::Connection;

use super::ImageId;
use super::store::{ImageError, ImageLimits};

const VICTIM_BATCH: usize = 100;

/// 새 이미지(`new_bytes`)가 들어갈 자리를 만든다 — 희생 행을 **삭제**하고 파일을 지울 `image_id` 목록을 돌려준다.
/// 호출자 트랜잭션 안에서 부른다(실패하면 삭제도 되돌려진다). 희생이 바닥나도 안 들어가면 `Io(StorageFull)`.
pub(super) fn make_room(
    conn: &Connection,
    plugin_ref: i64,
    new_id: &ImageId,
    new_bytes: u64,
    limits: &ImageLimits,
) -> Result<Vec<ImageId>, ImageError> {
    let db = |e: rusqlite::Error| ImageError::Db(e.to_string());
    let (mut bytes, mut count) = mam_db::plugin_images::usage(conn, plugin_ref).map_err(db)?;
    let mut removed = Vec::new();
    let over = |bytes: u64, count: u32| {
        bytes.saturating_add(new_bytes) > limits.quota_bytes
            || count.saturating_add(1) > limits.max_files
    };
    while over(bytes, count) {
        let victims =
            mam_db::plugin_images::lru_victims(conn, plugin_ref, new_id.as_str(), VICTIM_BATCH)
                .map_err(db)?;
        if victims.is_empty() {
            return Err(ImageError::Io(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "plugin image quota exceeded",
            )));
        }
        for (id, size) in victims {
            if !over(bytes, count) {
                break;
            }
            if mam_db::plugin_images::delete(conn, plugin_ref, &id).map_err(db)? {
                bytes = bytes.saturating_sub(size);
                count = count.saturating_sub(1);
                if let Some(id) = ImageId::parse(&id) {
                    removed.push(id);
                }
            }
        }
    }
    Ok(removed)
}
