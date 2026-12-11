// 보강 통합 시험용 구성 provider — shape `series`. 파일 이름의 첫 `_` 앞을 시리즈 key·제목으로, 시즌 1 `attrs` 를 낸다 (권한 없이 `attrs` 가 기록돼야 한다).
mam.providers.register('series', (p) => {
  const a = mam.host.call('asset.get', { assetId: p.assetId });
  const show = a.fileName.split('_')[0];
  return {
    path: [{ key: show, title: show }, { key: 's1', title: 'Season 1', attrs: { season: 1 } }],
    attrs: { season: 1, episode: 1 },
  };
});
