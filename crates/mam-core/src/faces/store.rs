//! 파일 쪽 저장소 — 얼굴 벡터(`MAMData/faces/<model_id>/raw.f16`)와 얼굴 조각 캐시(`cache/faces/...`).
//!
//! 벡터 파일은 추가 전용이다 (`mam_vector::raw::RawFile`): 파일을 먼저 fsync 한 뒤 SQLite 에 `raw_offset` 을 커밋하므로
//! SQLite 가 가리키는 레코드가 없을 수는 없다. 얼굴 행을 지워도 파일 조각은 남는다(고아) — 모두 삭제 때 파일째 지운다.
//! 모델 ID 는 DB 에서 읽은 값이라 폴더 이름으로 쓰기 전에 검증한다 (경로 탈출 차단).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use mam_vector::raw::RawFile;

use super::types::{FaceError, Result};

/// 벡터 루트: `<MAMData>/faces`
pub fn vectors_dir(data_root: &Path) -> PathBuf {
    data_root.join("faces")
}

/// 벡터 차원 상한 — DB 의 `dimension` 값이 손상돼도 큰 버퍼를 할당하지 않는다 (SFace 128, 큰 모델도 512~1024)
pub(crate) const MAX_DIM: usize = 4096;

fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn raw_path(root: &Path, model_id: &str) -> Result<PathBuf> {
    if !valid_model_id(model_id) {
        return Err(FaceError::Invalid("model id"));
    }
    Ok(root.join(model_id).join("raw.f16"))
}

/// 벡터를 파일 끝에 추가하고 fsync 한 뒤 각 오프셋을 돌려준다. 호출자는 이 뒤에만 SQLite 를 커밋한다.
pub fn append_vectors(
    root: &Path,
    model_id: &str,
    dim: usize,
    vectors: &[Vec<f32>],
) -> Result<Vec<u64>> {
    if dim == 0 || dim > MAX_DIM {
        return Err(FaceError::Invalid("dimension"));
    }
    let path = raw_path(root, model_id)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = RawFile::open(&path, dim)?;
    let refs: Vec<&[f32]> = vectors.iter().map(Vec::as_slice).collect();
    let offsets = file.append(&refs)?;
    file.sync()?;
    Ok(offsets)
}

/// `offsets` 의 벡터를 읽는다. 파일 밖이거나 손상(구멍·NaN)이면 그 자리는 `None` — 호출자가 건너뛴다.
pub fn read_vectors(
    root: &Path,
    model_id: &str,
    dim: usize,
    offsets: &[u64],
) -> Result<Vec<Option<Vec<f32>>>> {
    if dim == 0 || dim > MAX_DIM {
        return Err(FaceError::Invalid("dimension"));
    }
    let path = raw_path(root, model_id)?;
    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(vec![None; offsets.len()]);
        }
        Err(e) => return Err(e.into()),
    };
    let len = file.metadata()?.len();
    let rec = dim as u64 * 2;
    let mut buf = vec![0u8; dim * 2];
    let mut out = Vec::with_capacity(offsets.len());
    for &off in offsets {
        if off.checked_add(rec).is_none_or(|end| end > len) {
            out.push(None);
            continue;
        }
        file.seek(SeekFrom::Start(off))?;
        file.read_exact(&mut buf)?;
        let v: Vec<f32> = buf
            .chunks_exact(2)
            .map(|c| half::f16::from_bits(u16::from_le_bytes([c[0], c[1]])).to_f32())
            .collect();
        out.push(v.iter().all(|x| x.is_finite()).then_some(v));
    }
    Ok(out)
}

/// 모델 벡터 파일의 길이 (없거나 모델 ID 가 이상하면 `None`)
pub(crate) fn model_file_len(root: &Path, model_id: &str) -> Option<u64> {
    let path = raw_path(root, model_id).ok()?;
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

/// 벡터 루트 전체를 지운다 (모든 모델). 없으면 no-op.
pub fn remove_vectors(root: &Path) -> Result<()> {
    match std::fs::remove_dir_all(root) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// 얼굴 조각 폴더: `<cache>/faces/<aa>/<bb>/<asset_id>` (`aa`/`bb` = asset_id 하위 16비트 — 폴더당 개수 억제)
pub fn crop_dir(cache_root: &Path, asset_id: i64) -> PathBuf {
    let id = asset_id as u64;
    cache_root
        .join("faces")
        .join(format!("{:02x}", id & 0xFF))
        .join(format!("{:02x}", (id >> 8) & 0xFF))
        .join(asset_id.to_string())
}

pub fn crop_path(cache_root: &Path, asset_id: i64, face_id: i64) -> PathBuf {
    crop_dir(cache_root, asset_id).join(format!("{face_id}.webp"))
}

/// 자산의 얼굴 조각 폴더를 지운다. 없으면 0.
pub fn remove_crops(cache_root: &Path, asset_id: i64) -> usize {
    usize::from(std::fs::remove_dir_all(crop_dir(cache_root, asset_id)).is_ok())
}

/// 얼굴 조각 캐시 전체(`<cache>/faces`)를 지운다.
pub fn remove_all_crops(cache_root: &Path) -> Result<()> {
    match std::fs::remove_dir_all(cache_root.join("faces")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// 조각을 임시 파일에 쓰고 rename 으로 놓는다.
pub fn write_crop(cache_root: &Path, asset_id: i64, face_id: i64, webp: &[u8]) -> Result<()> {
    mam_media::thumbnail::write_atomic(&crop_path(cache_root, asset_id, face_id), webp)
        .map_err(|e| FaceError::Io(std::io::Error::other(e.to_string())))
}

#[cfg(test)]
mod tests {
    //! 분류: Happy (왕복) / Validation (모델 ID 경로 탈출·차원) / Boundary (파일 밖 오프셋·없는 파일)
    use super::*;

    #[test]
    fn t_face_100_vectors_roundtrip_through_f16_and_out_of_range_or_missing_reads_are_none() {
        // Arrange
        let dir = tempfile::tempdir().unwrap();
        let v = vec![vec![0.5f32, -0.25, 1.0, 0.0], vec![1.0, 1.0, -1.0, 0.125]];

        // Act
        let offsets = append_vectors(dir.path(), "m-1", 4, &v).unwrap();
        let more = append_vectors(dir.path(), "m-1", 4, &v[..1]).unwrap();
        let got = read_vectors(
            dir.path(),
            "m-1",
            4,
            &[offsets[1], offsets[0], 9_999, more[0]],
        )
        .unwrap();
        let none = read_vectors(dir.path(), "other", 4, &[0]).unwrap();

        // Assert: 추가 전용(오프셋은 레코드 길이의 배수로 이어진다), f16 로 정확히 표현되는 값은 그대로, 밖이면 None
        assert_eq!(offsets, vec![0, 8]);
        assert_eq!(more, vec![16]);
        assert_eq!(got[0].as_deref(), Some(&v[1][..]));
        assert_eq!(got[1].as_deref(), Some(&v[0][..]));
        assert!(got[2].is_none());
        assert_eq!(got[3].as_deref(), Some(&v[0][..]));
        assert_eq!(none, vec![None]);
    }

    #[test]
    fn t_face_101_model_ids_and_dimensions_from_the_database_are_validated_before_touching_files() {
        // Arrange
        let dir = tempfile::tempdir().unwrap();

        // Act / Assert: 경로 탈출·빈 ID·이상한 차원은 파일을 만들거나 읽기 전에 거부한다
        for bad in ["../x", "a/b", r"a\b", "", "m.f16", &"x".repeat(65)] {
            assert!(matches!(
                append_vectors(dir.path(), bad, 4, &[vec![1.0; 4]]),
                Err(FaceError::Invalid("model id"))
            ));
            assert!(matches!(
                read_vectors(dir.path(), bad, 4, &[0]),
                Err(FaceError::Invalid("model id"))
            ));
        }
        for dim in [0usize, MAX_DIM + 1] {
            assert!(matches!(
                read_vectors(dir.path(), "m", dim, &[0]),
                Err(FaceError::Invalid("dimension"))
            ));
        }
        // 차원이 다른 벡터는 저장하지 않는다 (파일 길이가 어긋나지 않게)
        assert!(append_vectors(dir.path(), "m", 4, &[vec![1.0; 3]]).is_err());
    }
}
