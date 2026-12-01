use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use anineko_core::{AppSettings, MediaSourceItem, SourceProtocol};
use anineko_source::{
    DmhyProvider, MediaSourceProvider, MikanProvider, MockHlsAdapter, OnlineSourceAdapter,
    OnlineSourceProvider, OnlineStreamCandidate, SourceAggregator, SourceError, SourcePreference,
    SourceQuery, evaluate_release_title, parse_dmhy_rss, parse_mikan_rss, rank_source_items,
    score_source_item,
};

const MIKAN_RSS_FIXTURE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0">
  <channel>
    <title>Mikan Project - 葬送的芙莉莲</title>
    <link>https://mikanani.me/RSS/Search?searchstr=%E8%8A%99%E8%8E%89%E8%8E%B2</link>
    <description>Mikan Project RSS</description>
    <item>
      <guid isPermaLink="false">[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]</guid>
      <link>https://mikanani.me/Home/Episode/0123456789abcdef0123456789abcdef01234567</link>
      <title>[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]</title>
      <description><![CDATA[[LoliHouse] 葬送的芙莉莲 - 08 (456.2 MB)]]></description>
      <torrent xmlns="https://mikanani.me/0.1/">
        <link>https://mikanani.me/Home/Episode/0123456789abcdef0123456789abcdef01234567</link>
        <contentLength>478360371</contentLength>
        <pubDate>2025-10-18T14:20:00.000</pubDate>
      </torrent>
      <enclosure type="application/x-bittorrent" length="478360371" url="https://mikanani.me/Download/20251018/0123456789abcdef0123456789abcdef01234567.torrent" />
    </item>
    <item>
      <guid isPermaLink="false">[ANi] 葬送的芙莉莲 - 08 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4</guid>
      <link>https://mikanani.me/Home/Episode/fedcba9876543210fedcba9876543210fedcba98</link>
      <title>[ANi] 葬送的芙莉莲 - 08 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4</title>
      <torrent xmlns="https://mikanani.me/0.1/">
        <link>https://mikanani.me/Home/Episode/fedcba9876543210fedcba9876543210fedcba98</link>
        <contentLength>398458880</contentLength>
        <pubDate>2025-10-18T13:05:00.000</pubDate>
      </torrent>
      <enclosure type="application/x-bittorrent" length="398458880" url="https://mikanani.me/Download/20251018/fedcba9876543210fedcba9876543210fedcba98.torrent" />
    </item>
    <item>
      <guid isPermaLink="false">【喵萌奶茶屋】★10月新番★[葬送的芙莉莲 / Sousou no Frieren][08v2][1080p][简日双语]</guid>
      <link>https://mikanani.me/Home/Episode/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</link>
      <title>【喵萌奶茶屋】★10月新番★[葬送的芙莉莲 / Sousou no Frieren][08v2][1080p][简日双语]</title>
      <torrent xmlns="https://mikanani.me/0.1/">
        <contentLength>512000000</contentLength>
        <pubDate>2025-10-18T16:00:00.000</pubDate>
      </torrent>
      <enclosure type="application/x-bittorrent" length="512000000" url="https://mikanani.me/Download/20251018/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.torrent" />
    </item>
  </channel>
</rss>"#;

// Note: base32 `AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH` decodes to hex `0123456789abcdef0123456789abcdef01234567`!
const DMHY_RSS_FIXTURE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0">
  <channel>
    <title>動漫花園資源網</title>
    <link>https://share.dmhy.org</link>
    <item>
      <title><![CDATA[[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]]]></title>
      <link>https://share.dmhy.org/topics/view/680001_LoliHouse_Frieren_08.html</link>
      <pubDate>Sat, 18 Oct 2025 14:22:00 +0800</pubDate>
      <description><![CDATA[<p>文件大小: 456.2 MB</p>]]></description>
      <enclosure url="magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH&amp;dn=Frieren08&amp;tr=http%3A%2F%2Fopen.acgtracker.com%3A1096%2Fannounce" type="application/x-bittorrent" length="0" />
    </item>
    <item>
      <title>[VCB-Studio] Sousou no Frieren [01-12][Ma10p_1080p][BDRip][x265_flac][简繁内封].mkv</title>
      <link>https://share.dmhy.org/topics/view/680099_VCB_Frieren_Batch.html</link>
      <pubDate>Sun, 19 Oct 2025 11:00:00 +0800</pubDate>
      <description><![CDATA[Archive size 8.5 GiB]]></description>
      <enclosure url="magnet:?xt=urn:btih:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB&amp;dn=VCB-Frieren" type="application/x-bittorrent" length="0" />
    </item>
    <item>
      <title>[UnknownSub] Sousou no Frieren - 05 [720p AVC AAC][内嵌字幕].mp4</title>
      <link>https://share.dmhy.org/topics/view/679005_Unknown_05.html</link>
      <pubDate>Sat, 04 Oct 2025 10:00:00 +0800</pubDate>
      <enclosure url="magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc" type="application/x-bittorrent" length="220000000" />
    </item>
  </channel>
</rss>"#;

struct FixtureProvider {
    id: &'static str,
    items: Vec<MediaSourceItem>,
}

impl MediaSourceProvider for FixtureProvider {
    fn provider_id(&self) -> &'static str {
        self.id
    }

    fn search(&self, _query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        Ok(self.items.clone())
    }
}

struct FailingProvider(&'static str);

impl MediaSourceProvider for FailingProvider {
    fn provider_id(&self) -> &'static str {
        self.0
    }

    fn search(&self, _query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        Err(SourceError::Network("simulated upstream timeout".into()))
    }
}

fn make_item(title: &str, seeders: Option<u32>) -> MediaSourceItem {
    MediaSourceItem {
        id: title.to_owned(),
        provider: "test".to_owned(),
        title: title.to_owned(),
        protocol: SourceProtocol::BitTorrent,
        uri: format!("magnet:?xt=urn:btih:{:040x}", title.len()),
        info_hash: None,
        fansub_group: None,
        episode: None,
        resolution: None,
        video_codec: None,
        subtitle_tags: Vec::new(),
        file_size_bytes: Some(450_000_000),
        seeders,
        leechers: None,
        published_at: None,
        quality_score: 0,
        score_reasons: Vec::new(),
    }
}

#[test]
fn parses_mikan_rss_fixture_with_hashes_sizes_and_metadata() {
    let items = parse_mikan_rss(MIKAN_RSS_FIXTURE).expect("parse mikan");
    assert_eq!(items.len(), 3);

    let loli = &items[0];
    assert_eq!(loli.provider, "mikan");
    assert_eq!(loli.protocol, SourceProtocol::BitTorrent);
    assert_eq!(
        loli.info_hash.as_deref(),
        Some("0123456789abcdef0123456789abcdef01234567")
    );
    assert_eq!(loli.file_size_bytes, Some(478_360_371));
    assert_eq!(loli.fansub_group.as_deref(), Some("LoliHouse"));
    assert_eq!(loli.episode, Some(8.0));
    assert_eq!(loli.resolution.as_deref(), Some("1080p"));
    assert_eq!(loli.video_codec.as_deref(), Some("HEVC"));
    assert_eq!(
        loli.published_at.as_deref(),
        Some("2025-10-18T14:20:00.000")
    );
    assert!(loli.uri.ends_with(".torrent"));

    let ani = &items[1];
    assert_eq!(ani.fansub_group.as_deref(), Some("ANi"));
    assert_eq!(ani.file_size_bytes, Some(398_458_880));

    let nyaa_tea = &items[2];
    assert_eq!(nyaa_tea.fansub_group.as_deref(), Some("喵萌奶茶屋"));
    assert_eq!(nyaa_tea.episode, Some(8.0));
}

#[test]
fn parses_dmhy_rss_fixture_converting_base32_btih_and_extracting_description_size() {
    let items = parse_dmhy_rss(DMHY_RSS_FIXTURE).expect("parse dmhy");
    assert_eq!(items.len(), 3);

    let loli = &items[0];
    assert_eq!(loli.provider, "dmhy");
    assert!(loli.uri.starts_with("magnet:?xt=urn:btih:"));
    assert!(loli.uri.contains("&dn=Frieren08")); // XML &amp; unescaped
    // Base32 BTIH decoded into lowercase 40-char hex matching Mikan!
    assert_eq!(
        loli.info_hash.as_deref(),
        Some("0123456789abcdef0123456789abcdef01234567")
    );
    // Enclosure length was 0, fell back to "456.2 MB" from description.
    let size = loli.file_size_bytes.expect("parsed size");
    assert!((478_000_000..=479_000_000).contains(&size));

    let vcb = &items[1];
    assert_eq!(vcb.fansub_group.as_deref(), Some("VCB-Studio"));
    assert_eq!(
        vcb.info_hash.as_deref(),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
    assert!(vcb.file_size_bytes.unwrap_or(0) > 8_000_000_000);
}

#[test]
fn quality_scorer_ranks_releases_deterministically_within_0_to_100() {
    let pref = SourcePreference::default();

    let bdrip_vcb = make_item(
        "[VCB-Studio] Sousou no Frieren - 08v2 [BDRip 1080p HEVC-10bit FLAC][简繁内封字幕].mkv",
        Some(120),
    );
    let lolihouse_webrip = make_item(
        "[LoliHouse] 葬送的芙莉莲 - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
        Some(80),
    );
    let ani_webdl_cht = make_item(
        "[ANi] 葬送的芙莉莲 - 08 [1080P][WEB-DL][AAC AVC][CHT].mp4",
        Some(40),
    );
    let unknown_720p_hardsub = make_item(
        "[RandomGroup] Sousou no Frieren - 08 [720p AVC AAC][内嵌字幕].mp4",
        Some(0),
    );

    let ranked = rank_source_items(
        vec![
            unknown_720p_hardsub,
            ani_webdl_cht,
            lolihouse_webrip,
            bdrip_vcb,
        ],
        &pref,
    );

    // All scores strictly clamped into 0..=100.
    for item in &ranked {
        assert!(
            (0..=100).contains(&item.quality_score),
            "score out of range: {}",
            item.quality_score
        );
        assert!(!item.score_reasons.is_empty());
    }

    // VCB BDRip 1080p HEVC-10bit FLAC v2 + 120 seeders & LoliHouse WebRip beat ANi AVC CHT & unknown 720p.
    assert!(ranked[0].quality_score >= ranked[1].quality_score);
    assert!(ranked[1].quality_score > ranked[2].quality_score);
    assert!(ranked[2].quality_score > ranked[3].quality_score);
    assert_eq!(ranked[3].fansub_group.as_deref(), Some("RandomGroup"));

    // Verify revision v3 > v2 > v1 for otherwise identical releases.
    let v1 = score_source_item(
        &make_item("[LoliHouse] Frieren - 08 [1080p HEVC-10bit][CHS]", Some(20)),
        &pref,
    );
    let v2 = score_source_item(
        &make_item(
            "[LoliHouse] Frieren - 08v2 [1080p HEVC-10bit][CHS]",
            Some(20),
        ),
        &pref,
    );
    let v3 = score_source_item(
        &make_item(
            "[LoliHouse] Frieren - 08v3 [1080p HEVC-10bit][CHS]",
            Some(20),
        ),
        &pref,
    );
    assert!(v3.score > v2.score);
    assert!(v2.score > v1.score);

    // Verify blocked group drops to bottom.
    let mut blocked_pref = SourcePreference::default();
    blocked_pref.blocked_groups.push("LoliHouse".to_owned());
    let blocked_score = score_source_item(
        &make_item("[LoliHouse] Frieren - 08 [1080p HEVC-10bit][CHS]", Some(20)),
        &blocked_pref,
    );
    assert!(blocked_score.score < v1.score);
    assert!(blocked_score.score >= 0);

    // Verify helper `evaluate_release_title` and `SourcePreference::from_app_settings`.
    let settings = AppSettings::default();
    let from_settings = SourcePreference::from_app_settings(&settings);
    assert_eq!(
        from_settings.preferred_groups,
        settings.preferred_fansub_groups
    );
    let (parsed, score, reasons) = evaluate_release_title(
        "[LoliHouse] 葬送的芙莉莲 - 01 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
        &settings.preferred_fansub_groups,
    );
    assert_eq!(parsed.fansub_group.as_deref(), Some("LoliHouse"));
    assert!(score > 60 && score <= 100);
    assert!(!reasons.is_empty());
}

#[test]
fn aggregator_deduplicates_mikan_and_dmhy_filters_episode_and_tolerates_failures() {
    let mikan_items = parse_mikan_rss(MIKAN_RSS_FIXTURE).expect("mikan");
    let dmhy_items = parse_dmhy_rss(DMHY_RSS_FIXTURE).expect("dmhy");

    let aggregator = SourceAggregator::new()
        .with_provider(Box::new(FixtureProvider {
            id: "mikan",
            items: mikan_items,
        }))
        .with_provider(Box::new(FixtureProvider {
            id: "dmhy",
            items: dmhy_items,
        }))
        .with_provider(Box::new(OnlineSourceProvider::new(
            MockHlsAdapter::default(),
        )))
        .with_provider(Box::new(FailingProvider("flaky-tracker")));

    let query = SourceQuery::new("葬送的芙莉莲").with_episode(8.0);
    let pref = SourcePreference::default();
    let report = aggregator.search_with_report(&query, &pref);

    // Partial failure captured without aborting search.
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].provider_id, "flaky-tracker");

    // Episode 5 item from DMHY must be filtered out; episode 8 + batch [01-12] + mock HLS kept.
    assert!(!report.items.iter().any(|i| i.episode == Some(5.0)));
    assert!(
        report
            .items
            .iter()
            .any(|i| i.fansub_group.as_deref() == Some("VCB-Studio"))
    );
    assert!(
        report
            .items
            .iter()
            .any(|i| i.protocol == SourceProtocol::Hls)
    );

    // LoliHouse ep 8 appeared in BOTH Mikan (.torrent) and DMHY (base32 magnet) with the exact
    // same info hash -> deduplicated into 1 item with magnet URI and exact Mikan byte size!
    let loli_matches: Vec<&MediaSourceItem> = report
        .items
        .iter()
        .filter(|i| i.info_hash.as_deref() == Some("0123456789abcdef0123456789abcdef01234567"))
        .collect();
    assert_eq!(loli_matches.len(), 1);
    assert!(loli_matches[0].uri.starts_with("magnet:?"));
    assert_eq!(loli_matches[0].file_size_bytes, Some(478_360_371));

    // Sorted descending by quality_score.
    for pair in report.items.windows(2) {
        assert!(pair[0].quality_score >= pair[1].quality_score);
    }

    // If ALL providers fail, `search` returns Err.
    let all_fail = SourceAggregator::new().with_provider(Box::new(FailingProvider("down")));
    assert!(all_fail.search(&query, &pref).is_err());
}

#[test]
fn custom_online_source_adapter_maps_to_hls_items() {
    struct CustomAdapter;
    impl OnlineSourceAdapter for CustomAdapter {
        fn adapter_id(&self) -> &'static str {
            "custom-hls"
        }
        fn display_name(&self) -> &'static str {
            "Custom CDN"
        }
        fn search_streams(
            &self,
            query: &SourceQuery,
        ) -> Result<Vec<OnlineStreamCandidate>, SourceError> {
            Ok(vec![OnlineStreamCandidate {
                id: "ep1".to_owned(),
                title: format!("[Custom CDN] {} - 01 [1080p][CHS]", query.keyword),
                stream_url: "https://cdn.example/frieren/1/master.m3u8".to_owned(),
                episode: Some(1.0),
                resolution: Some("1080p".to_owned()),
                subtitle_tags: vec!["CHS".to_owned()],
                referer: None,
                headers: Vec::new(),
            }])
        }
    }

    let provider = OnlineSourceProvider::new(CustomAdapter);
    let items = provider
        .search(&SourceQuery::new("Frieren"))
        .expect("custom search");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].protocol, SourceProtocol::Hls);
    assert_eq!(items[0].uri, "https://cdn.example/frieren/1/master.m3u8");
}

#[test]
fn mikan_and_dmhy_providers_fetch_rss_over_loopback_http() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");

            let body = if first.starts_with("GET /RSS/Search?searchstr=") {
                MIKAN_RSS_FIXTURE
            } else if first.starts_with("GET /topics/rss/rss.xml?keyword=") {
                DMHY_RSS_FIXTURE
            } else {
                panic!("unexpected RSS request: {first}");
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write");
        }
    });

    let base = format!("http://{addr}");
    let mikan = MikanProvider::new(&base);
    let dmhy = DmhyProvider::new(&base);
    let query = SourceQuery::new("葬送的芙莉莲");

    let m_items = mikan.search(&query).expect("mikan http");
    assert_eq!(m_items.len(), 3);

    let d_items = dmhy.search(&query).expect("dmhy http");
    assert_eq!(d_items.len(), 3);

    handle.join().expect("server thread done");
}

#[test]
fn default_aggregator_registers_only_real_providers_without_mock_hls() {
    let agg = SourceAggregator::with_default_providers();
    let ids = agg.provider_ids();
    assert_eq!(ids, vec!["mikan", "dmhy"]);
    assert!(!ids.contains(&"online-hls-mock"));
}

#[test]
fn aggregator_uses_fallback_keywords_and_unnumbered_episode_flag() {
    struct KeywordProvider;

    impl MediaSourceProvider for KeywordProvider {
        fn provider_id(&self) -> &'static str {
            "kw-test"
        }

        fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
            if query.keyword == "Sousou no Frieren" {
                Ok(vec![MediaSourceItem {
                    id: "kw-1".into(),
                    provider: "kw-test".into(),
                    title: "[LoliHouse] Sousou no Frieren Movie [WebRip 1080p HEVC].mkv".into(),
                    protocol: SourceProtocol::BitTorrent,
                    uri: "magnet:?xt=urn:btih:dddddddddddddddddddddddddddddddddddddddd".into(),
                    info_hash: Some("dddddddddddddddddddddddddddddddddddddddd".into()),
                    fansub_group: Some("LoliHouse".into()),
                    episode: None,
                    resolution: Some("1080p".into()),
                    video_codec: Some("HEVC".into()),
                    subtitle_tags: vec![],
                    file_size_bytes: None,
                    seeders: Some(10),
                    leechers: None,
                    published_at: None,
                    quality_score: 0,
                    score_reasons: vec![],
                }])
            } else {
                Ok(Vec::new())
            }
        }
    }

    let agg = SourceAggregator::new().with_provider(Box::new(KeywordProvider));
    let strict_query = SourceQuery::new("葬送的芙莉莲 剧场版")
        .with_fallback_keyword("Sousou no Frieren")
        .with_episode(1.0);
    let strict_items = agg
        .search(&strict_query, &SourcePreference::default())
        .expect("strict search");
    assert!(
        strict_items.is_empty(),
        "unnumbered movie release must not match when allow_unnumbered_episode is false"
    );

    let movie_query = strict_query.with_allow_unnumbered_episode(true);
    let movie_items = agg
        .search(&movie_query, &SourcePreference::default())
        .expect("fallback movie search");
    assert_eq!(movie_items.len(), 1);
    assert_eq!(movie_items[0].id, "kw-1");
}
