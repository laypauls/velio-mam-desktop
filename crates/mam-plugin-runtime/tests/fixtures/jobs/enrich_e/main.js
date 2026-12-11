// 보강 통합 시험용 provider — 입력은 노드뿐이다. 제목이 `slow` 로 시작하면 호출 타임아웃을 넘겨 결함을 만든다. 그 밖에는 판단 보류(`{}`).
mam.providers.register('tmdb', (p) => {
  if (p.kind !== 'enrichment' || p.shape !== 'series' || typeof p.revision !== 'number') throw new Error('bad params');
  if (!p.node || p.node.depth !== 1 || typeof p.node.key !== 'string' || typeof p.node.title !== 'string' || typeof p.node.attrs !== 'object') throw new Error('bad node');
  if (p.assetId !== undefined || p.assetIds !== undefined) throw new Error('asset leaked');
  if (p.node.title.indexOf('slow') === 0) { const t = Date.now(); while (Date.now() - t < 1500) {} }
  return {};
});
