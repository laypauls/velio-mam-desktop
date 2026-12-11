// 구성 보기 통합 시험용 — 실제 런타임·워커. 관리 폴더 기준 첫 폴더 이름을 시리즈로, 파일 이름을 정렬 키로 돌려준다.
// label 은 호출 시점의 형제 수(자기 자신 포함) — 형제 재처리로 다시 실행됐는지 시험이 알 수 있다.
mam.providers.register('tv', (p) => {
  if (p.kind !== 'structure') return null;
  const a = mam.host.call('asset.get', { assetId: p.assetId });
  if (typeof a.relPath !== 'string') return null; // 관리 폴더 밖
  const parts = a.relPath.split('/');
  if (parts.length < 2) return null;
  const sib = mam.host.call('asset.siblings', { assetId: p.assetId });
  if (a.fileName.startsWith('review')) {
    return { path: [{ key: parts[0].toLowerCase(), title: parts[0] }], sort: a.fileName, label: String(sib.items.length), confidence: 0.2 };
  }
  return { path: [{ key: parts[0].toLowerCase(), title: parts[0] }], sort: a.fileName, label: String(sib.items.length) };
});
// 두 번째 구성 — 같은 자산을 다른 트리로 분류한다 (구성 2개에 같은 자산 소속)
mam.providers.register('alt', (p) => {
  const a = mam.host.call('asset.get', { assetId: p.assetId });
  return { path: [{ key: 'all', title: 'All' }], sort: a.sizeBytes };
});
