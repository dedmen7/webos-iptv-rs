use serde_json::json;
use url::Url;
use webos_iptv_rs::{
    catalog::{
        Catalog, Item, Kind, LiveGroups, Source, preferred_content, xtream_catalog, xtream_episodes,
    },
    guide, playlist,
    series::SeriesProgress,
    subtitles::{
        Download, MOVIE_HASH_BLOCK, automatic_candidates, caption_label, decode_bytes,
        embedded_matches_edition, english_cc_search_url, fits_duration, inferred_movie_imdb,
        movie_hash, needs_fallback, rank, rank_versions, read_opensubtitles,
        read_opensubtitles_hash, read_subdl, search_url, shortlist, webvtt,
    },
};

#[test]
fn m3u_distinguishes_radio_from_television_in_mixed_playlists() {
    let source = Url::parse("https://example.test/playlist.m3u").unwrap();
    let items = playlist::parse(
        concat!(
            "#EXTM3U\n",
            "#EXTINF:-1 group-title=\"TV & Radio\",Studio TV\n/live/tv.m3u8\n",
            "#EXTINF:-1 group-title=\"Gemengd\" radio=\"TRUE\",Studio Radio\n/live/studio.m3u8\n",
            "#EXTINF:-1 group-title=\"NL - Radiozenders\",Zender FM\n/live/fm.ts\n",
            "#EXTINF:-1 group-title=\"Radio\" radio=\"false\",Studio webcam\n/live/webcam.ts\n",
            "#EXTINF:-1,Losse stream\n/live/audio.MP3?format=live\n",
        ),
        &source,
    );
    let kinds: Vec<_> = items.iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds,
        [
            Kind::Live,
            Kind::Radio,
            Kind::Radio,
            Kind::Live,
            Kind::Radio
        ]
    );
}

#[test]
fn xtream_radio_keeps_live_stream_urls_and_skips_tv_replay() {
    let source = Source {
        server: "https://example.test/provider".into(),
        username: "fixture".into(),
        password: "fixture".into(),
        ..Source::default()
    };
    let categories = json!([
        {"category_id": "1", "category_name": "TV & Radio"},
        {"category_id": "2", "category_name": "NL - Radio"},
    ]);
    let rows = json!([
        {"stream_id": 7, "name": "Studio TV", "category_id": "1"},
        {"stream_id": 8, "name": "Zender FM", "category_id": "2", "tv_archive": 1},
        {"stream_id": 9, "name": "Station", "category_id": "1", "is_radio": true, "container_extension": "mp3"},
    ]);
    let items = xtream_catalog(&source, Kind::Live, &categories, &rows);
    assert_eq!(items[0].kind, Kind::Live);
    let station = &items[1];
    assert_eq!(station.kind, Kind::Radio);
    assert!(station.archive.is_none());
    let url = station.playback_url(&source).unwrap();
    assert_eq!(url.path(), "/provider/live/fixture/fixture/8.m3u8");
    assert!(
        station
            .alternate_live_url(&source, &url)
            .unwrap()
            .path()
            .ends_with("/8.ts")
    );
    assert_eq!(items[2].kind, Kind::Radio);
    assert!(items[2].stream.ends_with("/live/fixture/fixture/9.mp3"));
}

#[test]
fn m3u_replay_respects_channel_overrides_and_resolves_the_programme_template() {
    let base = Url::parse("https://example.test/playlist.m3u").unwrap();
    let stations = playlist::parse(
        concat!(
            "#EXTM3U catchup=\"default\" catchup-source=\"/archive/{catchup-id}?from=${utc}&to={utcend}\" catchup-days=\"2\"\n",
            "#EXTINF:-1,Replay\n/live/1.m3u8\n",
            "#EXTINF:-1 catchup-enable=\"0\",Live only\n/live/2.m3u8\n"
        ),
        &base,
    );
    let programmes = guide::parse(
        r#"<tv><programme channel="test" catchup-id="one/two" start="20261126100000 +0000" stop="20261126103000 +0000"><title>News</title></programme></tv>"#,
        0, i64::MAX,
    ).unwrap();
    let programme = &programmes[0];
    let rules = stations[0].archive.as_ref().unwrap();
    assert!(rules.available(
        programme.start_unix,
        programme.stop_unix,
        programme.stop_unix
    ));
    assert!(!rules.available(
        programme.start_unix,
        programme.stop_unix,
        programme.start_unix + 3 * 86_400
    ));
    assert!(stations[1].archive.is_none());
    assert_eq!(
        rules
            .template_url(&stations[0], programme, programme.stop_unix)
            .unwrap()
            .path(),
        "/archive/one%2Ftwo"
    );
    let mut no_id = programme.clone();
    no_id.catchup_id.clear();
    assert!(
        rules
            .template_url(&stations[0], &no_id, programme.stop_unix)
            .is_none()
    );
    let appended = playlist::parse(
        concat!(
            "#EXTM3U catchup=\"append\" catchup-source=\"?utc={utc}\" catchup-days=\"2\"\n",
            "#EXTINF:-1 catchup-days=\"1\",Replay\n/live/1.m3u8?token=demo#details\n",
            "#EXTINF:-1 catchup-days=\"0\",Disabled\n/live/2.m3u8\n"
        ),
        &base,
    );
    let archive = appended[0].archive.as_ref().unwrap();
    let target = archive
        .template_url(&appended[0], programme, programme.stop_unix)
        .unwrap();
    assert_eq!(
        target.query(),
        Some(format!("token=demo&utc={}", programme.start_unix).as_str())
    );
    assert_eq!(target.fragment(), Some("details"));
    assert!(!archive.available(
        programme.start_unix,
        programme.stop_unix,
        programme.start_unix + 86_401
    ));
    assert!(appended[1].archive.is_none());
}

#[test]
fn live_group_policy_applies_before_search_and_navigation_limits() {
    let item = |group: &str, id: &str| Item {
        kind: Kind::Live,
        category: group.into(),
        id: id.into(),
        title: format!("NL - Zender {id}"),
        stream: format!("https://example.test/{id}.m3u8"),
        ..Item::default()
    };
    let mut catalog = Catalog::new(vec![
        item("NL - A", "1"),
        item("NL - B", "2"),
        item("NL - C", "3"),
    ]);
    catalog.apply_live_groups(&LiveGroups {
        order: vec!["NL - C".to_owned()],
        hidden: ["NL - B".to_owned()].into_iter().collect(),
    });
    let mut guide = catalog.guide_channels();
    assert_eq!(guide.len(), 2);
    assert_eq!(guide.next().unwrap().id, "3");
    assert_eq!(guide.len(), 1);
    assert_eq!(guide.next().unwrap().id, "1");
    assert_eq!(catalog.search("zender", "", true, 1), (vec![2], 2));
    assert_eq!(
        catalog
            .visible_items(true)
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["3", "1"]
    );
    assert_eq!(catalog.categories(true), ["NL - A", "NL - B", "NL - C"]);
}

#[test]
fn xtream_zapping_uses_the_group_id_when_group_names_are_missing() {
    let source = Source {
        server: "https://example.test".into(),
        ..Source::default()
    };
    let stations = xtream_catalog(
        &source,
        Kind::Live,
        &json!(null),
        &json!([
            {"stream_id":1,"category_id":"7","name":"NL| NPO1 4K"},
            {"stream_id":2,"category_id":"7","name":"NL| NPO2 4K"},
            {"stream_id":3,"category_id":"8","name":"FR| Cinéma"},
        ]),
    );
    let catalog = Catalog::new(stations);
    let (previous, next) = catalog.live_neighbors(&catalog.items[0], false).unwrap();
    assert_eq!((previous.id.as_str(), next.id.as_str()), ("2", "2"));
    assert!(!preferred_content(&catalog.items[2]));
}

#[test]
fn xtream_keeps_provider_base_and_escapes_credentials() {
    let source = Source {
        server: "https://example.test/provider/".into(),
        username: "user/name".into(),
        password: "p&ss?".into(),
        ..Source::default()
    };
    let api = source.api("get_vod_info", Some(("vod_id", "77"))).unwrap();
    assert_eq!(api.path(), "/provider/player_api.php");
    assert!(
        api.query_pairs()
            .any(|(key, value)| key == "password" && value == "p&ss?")
    );
    let items = xtream_catalog(
        &source,
        Kind::Movie,
        &json!([{ "category_id": "3", "category_name": "NL - Films" }]),
        &json!([{ "stream_id": 77, "name": "Voorbeeld", "category_id": 3, "container_extension": "mkv" }]),
    );
    assert_eq!(items[0].category, "NL - Films");
    assert!(items[0].stream.is_empty());
    assert_eq!(items[0].extension, "mkv");
    assert_eq!(
        items[0].playback_url(&source).unwrap().as_str(),
        "https://example.test/provider/movie/user%2Fname/p&ss%3F/77.mkv"
    );
}

#[test]
fn xtream_keeps_alternate_movie_artwork_and_resolves_relative_links() {
    let source = Source {
        server: "https://example.test/provider/".into(),
        playlist: "https://live.test/iptv/list.m3u".into(),
        ..Source::default()
    };
    let categories = json!([]);
    let rows = json!([
        {"stream_id":1,"name":"Invalid primary","stream_icon":0,"cover":"poster?id=1"},
        {"stream_id":2,"name":"Two candidates","stream_icon":"posters/two.jpg","cover":"//images.test/two.jpg"},
        {"stream_id":3,"name":"Duplicate","stream_icon":"/art/three.jpg","cover":"https://example.test/art/three.jpg"}
    ]);
    let items = xtream_catalog(&source, Kind::Movie, &categories, &rows);
    let urls = items
        .iter()
        .map(|item| {
            let (primary, fallback) = item.poster_urls(&source);
            (
                primary.map(|url| url.to_string()),
                fallback.map(|url| url.to_string()),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        urls,
        [
            (
                Some("https://example.test/provider/poster?id=1".into()),
                None
            ),
            (
                Some("https://example.test/provider/posters/two.jpg".into()),
                Some("https://images.test/two.jpg".into())
            ),
            (Some("https://example.test/art/three.jpg".into()), None),
        ]
    );

    let mut details = items[0].clone();
    webos_iptv_rs::catalog::merge_movie_details(
        &mut details,
        &json!({"info":{"movie_image":"null","cover":"/art/details.jpg"}}),
    );
    let (primary, fallback) = details.poster_urls(&source);
    assert_eq!(
        primary.unwrap().as_str(),
        "https://example.test/provider/poster?id=1"
    );
    assert_eq!(fallback.unwrap().path(), "/art/details.jpg");

    let live = Item {
        kind: Kind::Live,
        poster: "channel.webp".into(),
        ..Item::default()
    };
    assert_eq!(
        live.poster_urls(&source).0.unwrap().as_str(),
        "https://live.test/iptv/channel.webp"
    );
    let old: Item = serde_json::from_value(json!({"poster":"/old.jpg"})).unwrap();
    assert_eq!(old.poster_urls(&source).0.unwrap().path(), "/old.jpg");
}

#[test]
fn public_tmdb_movie_posters_keep_the_provider_image_as_a_fallback() {
    let provider = "http://192.0.2.20/images/movies//1E5baAaEse26fej7uHcjOgEE2t2.jpg";
    let mut item = Item {
        poster: provider.into(),
        ..Item::default()
    };
    let source = Source::default();
    let (primary, fallback) = item.poster_urls(&source);
    assert_eq!(
        primary.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w342/1E5baAaEse26fej7uHcjOgEE2t2.jpg"
    );
    assert_eq!(fallback.unwrap().as_str(), provider);

    item.poster = format!("{provider}?user=fixture");
    let (primary, fallback) = item.poster_urls(&source);
    assert_eq!(primary.unwrap().as_str(), item.poster);
    assert!(fallback.is_none());

    item.kind = Kind::Live;
    item.poster = provider.into();
    assert_eq!(item.poster_urls(&source).0.unwrap().as_str(), provider);
}

#[test]
fn tmdb_artwork_urls_downscale_to_requested_thumb_size_without_upscaling() {
    use webos_iptv_rs::catalog::ThumbSize;

    let source = Source::default();
    let movie = Item {
        kind: Kind::Movie,
        poster: "https://image.tmdb.org/t/p/original/1E5baAaEse26fej7uHcjOgEE2t2.jpg".into(),
        backdrop: "https://image.tmdb.org/t/p/original/backdrop123.jpg".into(),
        ..Item::default()
    };

    let (small, small_fb) = movie.poster_urls_for(&source, ThumbSize::Small);
    assert_eq!(
        small.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w154/1E5baAaEse26fej7uHcjOgEE2t2.jpg"
    );
    assert_eq!(small_fb.unwrap().as_str(), movie.poster);

    let (grid, _) = movie.poster_urls_for(&source, ThumbSize::Grid);
    assert_eq!(
        grid.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w185/1E5baAaEse26fej7uHcjOgEE2t2.jpg"
    );

    let (card, _) = movie.poster_urls_for(&source, ThumbSize::Card);
    assert_eq!(
        card.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w342/1E5baAaEse26fej7uHcjOgEE2t2.jpg"
    );

    let (detail, _) = movie.poster_urls_for(&source, ThumbSize::Detail);
    assert_eq!(
        detail.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w342/1E5baAaEse26fej7uHcjOgEE2t2.jpg"
    );

    let (backdrop, backdrop_fb) = movie.backdrop_url_for(&source);
    assert_eq!(
        backdrop.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w780/backdrop123.jpg"
    );
    assert_eq!(backdrop_fb.unwrap().as_str(), movie.backdrop);

    // Already small HTTPS TMDB images are kept as-is, never upscaled.
    let tiny = Item {
        kind: Kind::Movie,
        poster: "https://image.tmdb.org/t/p/w154/tiny.jpg".into(),
        ..Item::default()
    };
    let (tiny_card, tiny_fb) = tiny.poster_urls_for(&source, ThumbSize::Card);
    assert_eq!(tiny_card.unwrap().as_str(), tiny.poster);
    assert!(tiny_fb.is_none());

    // HTTP TMDB URLs upgrade to HTTPS without upscaling small widths.
    let http_small = Item {
        kind: Kind::Movie,
        poster: "http://image.tmdb.org/t/p/w154/tiny.jpg".into(),
        ..Item::default()
    };
    let (upgraded, _) = http_small.poster_urls_for(&source, ThumbSize::Card);
    assert_eq!(
        upgraded.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w154/tiny.jpg"
    );

    // Series mirrors under /images/series/ also optimize to TMDB CDN with provider fallback.
    let series_provider = "http://192.0.2.20/images/series/1E5baAaEse26fej7uHcjOgEE2t2.jpg";
    let series = Item {
        kind: Kind::Series,
        poster: series_provider.into(),
        ..Item::default()
    };
    let (series_grid, series_fb) = series.poster_urls_for(&source, ThumbSize::Grid);
    assert_eq!(
        series_grid.unwrap().as_str(),
        "https://image.tmdb.org/t/p/w185/1E5baAaEse26fej7uHcjOgEE2t2.jpg"
    );
    assert_eq!(series_fb.unwrap().as_str(), series_provider);
}

#[test]
fn streaming_subtitle_parsers_skip_unknown_fields_and_unexpected_types() {
    let movie = Item {
        kind: Kind::Movie,
        title: "EN - Alpha Orbit (2026)".into(),
        year: "2026".into(),
        ..Item::default()
    };

    let subdl_json = br#"{
        "status": true,
        "huge_unused_blob": {"nested": [1, 2, 3, "ignored"]},
        "subtitles": [{
            "hi": true,
            "author": "ignored",
            "unpack_files": [{
                "language": "EN",
                "season": false,
                "episode": null,
                "format": "srt",
                "url": "/subtitle/12345.srt",
                "release_name": "Alpha.Orbit.2026.1080p.WEB-DL",
                "name": ["ignored-array"],
                "extra": {"a": 1}
            }]
        }]
    }"#;
    let parsed = webos_iptv_rs::subtitles::read_subdl_bytes(subdl_json, &movie).unwrap();
    let webos_iptv_rs::subtitles::SubDlParsed::Ok(list) = parsed else {
        panic!("expected SubDlParsed::Ok");
    };
    assert_eq!(list.len(), 1);
    assert!(list[0].is_english_cc());
    assert_eq!(list[0].name, "Alpha.Orbit.2026.1080p.WEB-DL");

    let os_json = br#"{
        "data": [{
            "id": "999",
            "attributes": {
                "moviehash_match": true,
                "language": "en",
                "release": "Alpha.Orbit.2026.WEB-DL",
                "hearing_impaired": true,
                "download_count": 4200,
                "comments": "giant unused text",
                "feature_details": {"season_number": null, "episode_number": null},
                "files": [{"file_id": 778899, "file_name": "alpha.srt"}]
            }
        }]
    }"#;
    let os_list =
        webos_iptv_rs::subtitles::read_opensubtitles_bytes(os_json, &movie, true).unwrap();
    assert_eq!(os_list.len(), 1);
    assert!(os_list[0].hash_match);
    assert_eq!(os_list[0].downloads, Some(4200));

    let dl_link = webos_iptv_rs::subtitles::opensubtitles_download_link_bytes(
        br#"{"link":"https://dl.example.test/sub.srt","remaining":99}"#,
    )
    .unwrap();
    assert_eq!(dl_link, "https://dl.example.test/sub.srt");
}

#[test]
fn xtream_live_can_retry_the_same_channel_using_the_other_output_format() {
    let mut source = Source {
        server: "https://example.test/provider/".into(),
        username: "user/name".into(),
        password: "p&ss?".into(),
        ..Source::default()
    };
    let items = xtream_catalog(
        &source,
        Kind::Live,
        &json!([]),
        &json!([{ "stream_id": 77, "name": "NL| NPO1 4K" }]),
    );
    let item = &items[0];
    let primary = item.playback_url(&source).unwrap();
    assert!(primary.path().ends_with("/77.m3u8"));
    let alternate = item.alternate_live_url(&source, &primary).unwrap();
    assert_eq!(
        alternate.as_str(),
        "https://example.test/provider/live/user%2Fname/p&ss%3F/77.ts"
    );
    assert_eq!(
        item.alternate_live_url(&source, &alternate),
        Some(primary.clone())
    );
    let unrelated_url = Url::parse("https://example.test/playlist/channel.m3u8").unwrap();
    assert!(item.alternate_live_url(&source, &unrelated_url).is_none());
    source.playlist = "https://example.test/playlist.m3u".into();
    let playlist_stream =
        Url::parse("https://example.test/provider/live/user/pass/77.m3u8?token=demo").unwrap();
    let from_playlist = Item {
        id: "m3u-fixture".into(),
        ..item.clone()
    };
    let alternate = from_playlist
        .alternate_live_url(&source, &playlist_stream)
        .unwrap();
    assert_eq!(
        alternate.as_str(),
        "https://example.test/provider/live/user/pass/77.ts?token=demo"
    );
    assert!(
        from_playlist
            .alternate_live_url(&source, &unrelated_url)
            .is_none()
    );
}

#[test]
fn live_neighbors_wrap_within_the_category_and_skip_duplicate_or_hidden_channels() {
    let live = |id: &str, title: &str, category: &str| Item {
        id: id.into(),
        title: title.into(),
        category: category.into(),
        kind: Kind::Live,
        stream: format!("https://example.test/{id}.m3u8"),
        ..Item::default()
    };
    let first = live("1", "NL| NPO1", "NL - Nederland");
    let catalog = Catalog::new(vec![
        first.clone(),
        first.clone(),
        live("2", "DE - Hidden", "NL - Nederland"),
        live("3", "NL| NPO2", "NL - Nederland"),
        live("4", "NL| NPO3", "NL - Nederland"),
        live("3", "NL| NPO2", "NL - Nederland"),
        live("5", "UK - News", "UK - News"),
    ]);
    let (previous, next) = catalog.live_neighbors(&first, true).unwrap();
    assert_eq!((previous.id.as_str(), next.id.as_str()), ("4", "3"));
    let (previous, next) = catalog.live_neighbors(previous, true).unwrap();
    assert_eq!((previous.id.as_str(), next.id.as_str()), ("3", "1"));
    let (previous, next) = catalog.live_neighbors(&catalog.items[6], true).unwrap();
    assert_eq!((previous.id.as_str(), next.id.as_str()), ("4", "1"));
    let (previous, next) = catalog.live_neighbors(&catalog.items[2], true).unwrap();
    assert_eq!((previous.id.as_str(), next.id.as_str()), ("4", "1"));
    let mut without_news = catalog;
    let hidden = LiveGroups {
        hidden: ["UK - News".into()].into_iter().collect(),
        ..LiveGroups::default()
    };
    without_news.apply_live_groups(&hidden);
    let (previous, next) = without_news
        .live_neighbors(&without_news.items[6], true)
        .unwrap();
    assert_eq!((previous.id.as_str(), next.id.as_str()), ("4", "1"));
    assert!(
        Catalog::new(vec![first.clone()])
            .live_neighbors(&first, true)
            .is_none()
    );
}

#[test]
fn xtream_accepts_indexed_seasons_and_flat_episode_lists() {
    let source = Source {
        server: "https://host".into(),
        ..Source::default()
    };
    for rows in [
        json!([[{"id": 31, "episode_num": "1"}], [{"id": 32, "episode_num": 2, "season": "3"}]]),
        json!([{"id": 32, "episode_num": 2, "season_number": 3}, {"id": 31, "episode_num": 1}]),
    ] {
        let payload = json!({"episodes": rows});
        let episodes = xtream_episodes(&source, &Item::default(), &payload);
        assert_eq!(
            episodes
                .iter()
                .map(|e| (e.season, e.episode))
                .collect::<Vec<_>>(),
            [(1, 1), (3, 2)]
        );
    }
}

#[test]
fn xtream_episode_prefix_and_season_order() {
    let source = Source {
        server: "https://example.test".into(),
        ..Source::default()
    };
    let series = Item {
        id: "42".into(),
        title: "Voorbeeldserie".into(),
        kind: Kind::Series,
        ..Item::default()
    };
    let episodes = xtream_episodes(
        &source,
        &series,
        &json!({
            "episodes": {
                "10": [{"id": "10", "episode_num": 1, "title": "Later"}],
                "2": [{"id": "2", "episode_num": 1, "title": "Eerder"}]
            }
        }),
    );
    assert_eq!(
        episodes.iter().map(|item| item.season).collect::<Vec<_>>(),
        [2, 10]
    );
    assert_eq!(episodes[0].series_title, "Voorbeeldserie");
    assert_eq!(episodes[0].series_id, "42");
    assert!(episodes[0].stream.contains("/series/"));
}

#[test]
fn series_progress_resumes_or_moves_to_the_next_season() {
    let episodes = [
        Item {
            id: "end-of-season".into(),
            season: 1,
            episode: 8,
            ..Item::default()
        },
        Item {
            id: "new-season".into(),
            season: 2,
            episode: 1,
            ..Item::default()
        },
    ];
    let mut saved = SeriesProgress {
        series: Item::default(),
        episode_id: "end-of-season".into(),
        season: 1,
        episode: 8,
        finished: false,
    };
    assert_eq!(saved.target(&episodes).unwrap().id, "end-of-season");
    saved.finished = true;
    assert_eq!(saved.target(&episodes).unwrap().id, "new-season");
    saved.episode_id = "new-season".into();
    saved.season = 2;
    saved.episode = 1;
    assert!(saved.target(&episodes).is_none());
}

#[test]
fn series_progress_handles_changed_episode_ids_without_guessing() {
    let episode = Item {
        id: "new-id".into(),
        season: 2,
        episode: 3,
        ..Item::default()
    };
    let saved = SeriesProgress {
        series: Item::default(),
        episode_id: "old-id".into(),
        season: 2,
        episode: 3,
        finished: false,
    };
    assert_eq!(
        saved.target(std::slice::from_ref(&episode)).unwrap().id,
        "new-id"
    );
    let completed = SeriesProgress {
        finished: true,
        ..saved
    };
    assert_eq!(
        completed
            .matched_episode(std::slice::from_ref(&episode))
            .unwrap()
            .id,
        "new-id"
    );
    assert!(completed.target(std::slice::from_ref(&episode)).is_none());
    assert!(
        completed
            .matched_episode(&[
                episode.clone(),
                Item {
                    id: "duplicate".into(),
                    ..episode
                }
            ])
            .is_none()
    );
}

#[test]
fn playlist_handles_quoted_commas_relative_paths_and_unsafe_urls() {
    let base = Url::parse("https://example.test/path/list.m3u").unwrap();
    let data = "\u{feff}#EXTM3U x-tvg-url=\"guide.xml\"\n#EXTINF:-1 tvg-id=\"one\" group-title=\"NL, Nieuws\",Zender 1\nclip.m3u8\n#EXTINF:-1,Duplicate\nclip.m3u8\n#EXTINF:-1,Unsafe\njavascript:alert(1)";
    let items = playlist::parse(data, &base);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].category, "NL, Nieuws");
    assert_eq!(items[0].epg_id, "one");
    assert_eq!(items[0].stream, "https://example.test/path/clip.m3u8");
    assert_eq!(
        playlist::guide_url(data, &base).unwrap().path(),
        "/path/guide.xml"
    );
}

#[test]
fn programme_parser_applies_timezone_and_ignores_out_of_range_data() {
    let start = guide::unix_time("20261125210000 +0100").unwrap();
    let schedules = guide::parse(
        r#"<tv>
        <programme start="20261125210000 +0100" stop="20261125220000 +0100" channel="one"><title>Nieuws &amp; weer</title><desc>Laat</desc></programme>
        <programme start="20261101010000 +0000" channel="one"><title>Oud</title></programme>
        </tv>"#,
        start,
        start + 7200,
    ).unwrap();
    assert_eq!(schedules.len(), 1);
    assert_eq!(schedules[0].name(), "Nieuws & weer");
    assert_eq!(
        schedules[0].start_unix,
        guide::unix_time("20261125200000 +0000").unwrap()
    );
}

#[test]
fn query_prioritizes_matches_and_removes_known_foreign_languages() {
    let items = [
        "NL - De Vuurbeker",
        "DE - De Vuurbeker",
        "Vuurbéker",
        "EN - The Vuurbeker",
    ]
    .into_iter()
    .map(|title| Item {
        title: title.into(),
        ..Item::default()
    })
    .collect();
    let catalog = Catalog::new(items);
    let (indices, count) = catalog.search("vuurbeker", "", true, 2);
    assert_eq!(count, 3);
    assert_eq!(indices, [2, 0]);
    assert!(!preferred_content(&catalog.items[1]));
}

#[test]
fn episode_search_cleans_feed_suffixes_and_keeps_parent_identity() {
    let source = Source {
        server: "https://host".into(),
        ..Source::default()
    };
    let mut show = Item {
        kind: Kind::Series,
        title: "EN - Coast (2020) (US)".into(),
        imdb: "tt0000042".into(),
        ..Item::default()
    };
    let payload = json!({"info": {}, "episodes": {"6": [{"id": 31, "episode_num": 1}]}});
    let episode = xtream_episodes(&source, &show, &payload).remove(0);
    assert_eq!(episode.imdb, "tt0000042");
    for (provider, id, expected) in [
        (None, "parent_imdb_id", "0000042"),
        (Some("fixture"), "imdb_id", "tt0000042"),
    ] {
        let url = search_url(&episode, provider, "");
        assert!(url.query_pairs().any(|(k, v)| k == id && v == expected));
    }
    show.imdb.clear();
    for (raw, expected) in [
        ("EN - Coast (2020) (US)", "Coast"),
        ("Coast 4K (2020) [GB] 1080p", "Coast"),
        ("Coast (Part Two) (2020) (NL)", "Coast (Part Two)"),
        ("Coast (US)", "Coast (US)"),
        ("Coast (2020) (Final)", "Coast (2020) (Final)"),
    ] {
        show.title = raw.into();
        let episode = xtream_episodes(&source, &show, &payload).remove(0);
        assert_eq!(episode.series_title, raw);
        for (provider, key) in [(None, "query"), (Some("fixture"), "film_name")] {
            for url in [
                search_url(&episode, provider, ""),
                english_cc_search_url(&episode, provider),
            ] {
                for (field, value) in [
                    (key, expected),
                    ("season_number", "6"),
                    ("episode_number", "1"),
                ] {
                    assert!(
                        url.query_pairs().any(|(k, v)| k == field && v == value),
                        "{raw} {field}"
                    );
                }
            }
        }
    }
}

#[test]
fn subdl_rejects_conflicting_shows_even_when_episode_fields_match() {
    let mut episode = Item {
        kind: Kind::Episode,
        series_title: "EN - Coast (2020) (US)".into(),
        season: 6,
        episode: 1,
        imdb: "tt0000042".into(),
        ..Item::default()
    };
    for (title, name, release, keep) in [
        ("EN - Coast (2020) (US)", "Other.S06E01.nl.srt", "", false),
        ("Coast (2020)", "Coast.2011.S06E01.nl.srt", "", false),
        ("Coast (2020)", "Coast.S06E01.srt", "Other.S06E01", false),
        ("Coast (2020)", "Coastline.S06E01.srt", "", false),
        ("Coast (2020)", "Coast.S06E02.srt", "", false),
        ("Coast (2020)", "Coast.05x01.nl.srt", "", false),
        ("Coast (2020)", "Other.S06.E01.srt", "", false),
        ("Coast (2020)", "1080p.Other.S06E01.srt", "", false),
        ("Coast (2020)", "1080p.Coast.S06E01.srt", "", true),
        ("Coast (2020)", "WEB.DL.S06E01.srt", "", true),
        ("Coast (2020)", "Coast.1080p.WEB.DL.S06E01.srt", "", true),
        ("Coast (2020)", "Coast.2020.S06E01.1080p.srt", "", true),
        ("EN - Coast (2020) (US)", "Coast.S06E01.2026.srt", "", true),
        ("Coast (2020)", "S06E01.nl.srt", "1080p.WEB-DL", true),
        ("Coast (2020)", "Track 1", "", true),
        ("Coast (2020)", "Coast.6x1.srt", "", true),
        ("Coast 1999 (2020)", "Coast.1999.S06E01.srt", "", true),
        ("City & Coast (2020)", "City.Coast.S06E01.nl.srt", "", true),
        ("1989 (2020)", "1989.S06E01.srt", "", true),
    ] {
        episode.series_title = title.into();
        let body = json!({"status":true,"subtitles":[{"unpack_files":[{
            "language":"nl","format":"srt","url":"/subtitle/a","season":6,"episode":1,
            "name":name,"release_name":release
        }]}]});
        let webos_iptv_rs::subtitles::SubDlParsed::Ok(streamed) =
            webos_iptv_rs::subtitles::read_subdl_bytes(
                &serde_json::to_vec(&body).unwrap(),
                &episode,
            )
            .unwrap()
        else {
            panic!("expected a valid response");
        };
        assert_eq!(streamed, read_subdl(&body, &episode));
        assert_eq!(
            streamed.len(),
            usize::from(keep),
            "{title} {name} {release}"
        );
    }
}

#[test]
fn subdl_distinguishes_missing_release_years_from_conflicts() {
    let mut episode = Item {
        kind: Kind::Episode,
        series_title: "Coast".into(),
        season: 6,
        episode: 1,
        ..Item::default()
    };
    let body = json!({"subtitles":[{"unpack_files":[
        {"name":"Coast.2011.S06E01.srt","season":6,"episode":1,"language":"nl","format":"srt","url":"/subtitle/a"},
        {"name":"Track 1","season":6,"episode":1,"language":"nl","format":"srt","url":"/subtitle/b"}
    ]}]});
    assert_eq!(read_subdl(&body, &episode).len(), 2);
    episode.series_title = "Coast (2020)".into();
    episode.year = "2019".into();
    let rows = read_subdl(&body, &episode);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Track 1");
}

#[test]
fn episode_search_rejects_another_parent_with_the_same_episode_number() {
    let episode = Item {
        kind: Kind::Episode,
        season: 6,
        episode: 1,
        imdb: "tt0000042".into(),
        ..Item::default()
    };
    let row = |id| {
        json!({"attributes":{
            "language":"nl","release":"Chapter","files":[{"file_id":id}],
            "feature_details":{"parent_imdb_id":id,"imdb_id":1001,"season_number":6,"episode_number":1}
        }})
    };
    let body = json!({"data":[row(17),row(42)]});
    let matches = read_opensubtitles(&body, &episode);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].download, Download::OpenSubtitles("42".into()));
    assert_eq!(
        Some(matches),
        webos_iptv_rs::subtitles::read_opensubtitles_bytes(
            &serde_json::to_vec(&body).unwrap(),
            &episode,
            false
        )
    );
}

#[test]
fn subtitles_fall_back_for_plain_english_and_keep_the_requested_episode() {
    let item = Item {
        kind: Kind::Episode,
        season: 1,
        episode: 2,
        series_title: "NL - Voorbeeld".into(),
        ..Item::default()
    };
    let plain = read_opensubtitles(
        &json!({
            "data": [
                {"attributes": {"language":"nl","feature_details":{"season_number":1,"episode_number":1},"files":[{"file_id":2}]}},
                {"attributes": {"language":"en","release":"SD","hearing_impaired":false,"files":[{"file_id":3}]}}
            ]
        }),
        &item,
    );
    assert_eq!(plain.len(), 1);
    assert!(needs_fallback(&item, &plain));
    let fallback = read_subdl(
        &json!({ "subtitles": [{"unpack_files": [
            {"name":"Mis", "season":1,"episode":1,"format":"srt","language":"NL","url":"/subtitle/123/mis"},
            {"name":"Juist","season":1,"episode":2,"format":"srt","language":"NL","url":"/subtitle/123/juist"},
            {"name":"Anders","season":1,"episode":2,"format":"srt","language":"FR","url":"/subtitle/123/anders"}
        ]}]}),
        &item,
    );
    assert_eq!(fallback.len(), 1);
    assert!(!needs_fallback(&item, &fallback));
    let mut combined = plain;
    combined.extend(fallback);
    rank(&item, &mut combined);
    assert!(combined[0].label().contains("Nederlands · SubDL"));
    let query = search_url(&item, Some("example"), "");
    assert!(
        query
            .query_pairs()
            .any(|(key, value)| key == "episode_number" && value == "2")
    );
}

#[test]
fn english_cc_search_removes_provider_markers_and_filters_both_sources() {
    let movie = Item {
        title: "EN - Beacon (2026) (MULTI SUB)".into(),
        year: "2026".into(),
        ..Item::default()
    };
    let opensubtitles = english_cc_search_url(&movie, None);
    let query: std::collections::HashMap<_, _> = opensubtitles.query_pairs().collect();
    assert_eq!(
        query.get("query").map(|value| value.as_ref()),
        Some("Beacon")
    );
    assert_eq!(
        query.get("languages").map(|value| value.as_ref()),
        Some("en")
    );
    assert_eq!(
        query.get("hearing_impaired").map(|value| value.as_ref()),
        Some("only")
    );
    let subdl = english_cc_search_url(&movie, Some("fixture"));
    let query: std::collections::HashMap<_, _> = subdl.query_pairs().collect();
    assert_eq!(
        query.get("film_name").map(|value| value.as_ref()),
        Some("Beacon")
    );
    assert_eq!(
        query.get("languages").map(|value| value.as_ref()),
        Some("EN")
    );
    assert_eq!(query.get("hi").map(|value| value.as_ref()), Some("1"));
    let rows = read_subdl(
        &json!({"subtitles":[{"hi":true,"unpack_files":[
            {"name":"Caption", "format":"srt", "language":"EN", "url":"/subtitle/ch1/caption"},
            {"name":"Plain", "format":"srt", "language":"EN", "hi":false, "url":"/subtitle/ch1/plain"}
        ]}]}),
        &movie,
    );
    assert_eq!(rows.iter().filter(|entry| entry.is_english_cc()).count(), 1);
}

#[test]
fn subtitle_queries_stop_at_provider_tags_even_when_cast_billing_follows() {
    for name in [
        "EN - Garden Lights (2025) (MULTI SUB) STAGE NAME",
        "|NL| Garden Lights (2025) (multi subs) Stage Name",
        "Garden Lights (2025) (MultiSub) - Guest",
    ] {
        let movie = Item {
            title: name.into(),
            ..Item::default()
        };
        for (key, param) in [(None, "query"), (Some("fixture"), "film_name")] {
            for url in [
                search_url(&movie, key, ""),
                english_cc_search_url(&movie, key),
            ] {
                assert!(
                    url.query_pairs()
                        .any(|(k, v)| k == param && v == "Garden Lights"),
                    "{name}"
                );
                assert!(url.query_pairs().any(|(k, v)| k == "year" && v == "2025"));
            }
        }
    }
    assert_eq!(
        webos_iptv_rs::catalog::subtitle_title("The Garden (Part Two) at Night (2025)"),
        "The Garden (Part Two) at Night"
    );
}

#[test]
fn subtitle_queries_remove_billing_and_quality_without_losing_real_numbers() {
    for name in [
        "Garden Lights 2: Night Falls 4K (2025) STAGE NAME",
        "Garden Lights 2: Night Falls UHD HDR10 (2025) Stage Name",
        "Garden Lights 2: Night Falls (2025) 2160p",
    ] {
        let movie = Item {
            title: name.into(),
            ..Item::default()
        };
        for (key, param) in [(None, "query"), (Some("fixture"), "film_name")] {
            let url = english_cc_search_url(&movie, key);
            assert!(
                url.query_pairs()
                    .any(|(k, v)| k == param && v == "Garden Lights 2: Night Falls"),
                "{name}"
            );
            assert!(url.query_pairs().any(|(k, v)| k == "year" && v == "2025"));
        }
        let files = json!({"subtitles":[{"unpack_files":[
            {"language":"en","hi":true,"format":"srt","url":"/subtitle/1","name":"Garden.Lights.2.Night.Falls.2025.2160p"},
            {"language":"en","hi":true,"format":"srt","url":"/subtitle/2","name":"Garden.Lights.3.Night.Falls.2025.2160p"},
            {"language":"en","hi":true,"format":"srt","url":"/subtitle/3","name":"Garden.Lights.2.Night.Falls.2018.2160p"}
        ]}]});
        let rows = read_subdl(&files, &movie);
        assert_eq!(rows.len(), 1);
        assert!(matches!(&rows[0].download, Download::SubDl(url) if url.path() == "/subtitle/1"));
    }
}

#[test]
fn subtitle_movie_identity_is_checked_before_release_popularity() {
    let mut movie = Item {
        title: "Garden Lights (2025)".into(),
        year: "2025".into(),
        ..Item::default()
    };
    let result = |id, title, year, release, downloads| {
        json!({"attributes":{
            "language":"en","hearing_impaired":true,"download_count":downloads,
            "feature_details":{"title":title,"year":year,"imdb_id":id,"feature_type":"Movie"},
            "release":release,"files":[{"file_id":id}]
        }})
    };
    let body = json!({"data":[
        result(11,"Bright Lights in the Garden",2025,"Bright.Lights.in.the.Garden.2025.WEB-DL",9000),
        result(12,"Garden Lights",1998,"Garden.Lights.1998.WEB-DL",4000),
        result(13,"Garden Lights",2025,"Garden.Lights.2025.WEB-DL",5),
        result(14,"The Lights",2025,"The.Lights.2025.WEB-DL",5000),
        result(15,"",2025,"Another.Movie.2025.WEB-DL",5500)
    ]});
    for mut rows in [
        read_opensubtitles(&body, &movie),
        webos_iptv_rs::subtitles::read_opensubtitles_bytes(
            &serde_json::to_vec(&body).unwrap(),
            &movie,
            false,
        )
        .unwrap(),
    ] {
        rank_versions(&movie, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].download, Download::OpenSubtitles("13".into()));
        assert_eq!(automatic_candidates(&movie, &rows), rows);
    }
    let suffix = result(12, "Lights", 2025, "Lights.2025.WEB-DL", 4000);
    assert_eq!(
        inferred_movie_imdb(&json!({"data":[suffix,suffix]}), &movie),
        None
    );
    movie.imdb = "tt0000013".into();
    let by_id = json!({"data":[
        result(13,"Local name",2025,"Track 1",5),
        result(15,"Garden Lights",2025,"Garden.Lights.2025",5000)
    ]});
    let rows = read_opensubtitles(&by_id, &movie);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].download, Download::OpenSubtitles("13".into()));
}

#[test]
fn subtitle_movie_release_names_exclude_other_films_when_metadata_is_missing() {
    let movie = Item {
        title: "Garden Lights (2025)".into(),
        year: "2025".into(),
        ..Item::default()
    };
    let file = |id, name| json!({"language":"en","format":"srt","url":format!("/subtitle/{id}"),"hi":true,"name":name});
    let body = json!({"status":true,"subtitles":[{"unpack_files":[
        file(1,"The.Lights.2025.1080p.WEB-DL"),
        {"language":"en","hi":true,"format":"srt","url":"/subtitle/2",
         "release_name":"1080p WEBRip","name":"Garden.Lights.2025.WEBRip.en.SDH"},
        file(3,"Other.Garden.Lights.2025.WEB-DL"),
        file(4,"Garden.Lights.2002.1080p.WEB-DL"),
        file(5,"Other.Garden.Lights.1080p.WEB-DL"),
        file(6,"Bright.Garden.WEBRip.x265.en.SDH"),
        {"language":"en","hi":true,"format":"srt","url":"/subtitle/7",
         "release_name":"WEB-DL","name":"Other.Movie.2025.WEB-DL"}
    ]}]});
    let webos_iptv_rs::subtitles::SubDlParsed::Ok(streamed) =
        webos_iptv_rs::subtitles::read_subdl_bytes(&serde_json::to_vec(&body).unwrap(), &movie)
            .unwrap()
    else {
        panic!("expected valid response")
    };
    for rows in [read_subdl(&body, &movie), streamed] {
        assert_eq!(rows.len(), 1);
        assert!(matches!(&rows[0].download, Download::SubDl(url) if url.path() == "/subtitle/2"));
    }
}

#[test]
fn subtitle_release_keeps_years_in_a_title_and_generic_file_labels() {
    let movie = Item {
        title: "Garden 1999 (2025)".into(),
        ..Item::default()
    };
    let body = json!({"status":true,"subtitles":[{"unpack_files":[
        {"language":"en","format":"srt","url":"/subtitle/1","name":"Garden.1999.1080p.WEBRip"},
        {"language":"en","format":"srt","url":"/subtitle/2","name":"Garden.1999.2025.WEB-DL"},
        {"language":"en","format":"srt","url":"/subtitle/3","name":"Track 1"},
        {"language":"en","format":"srt","url":"/subtitle/4","name":"Garden.1999.2009.WEBRip"}
    ]}]});
    let results = read_subdl(&body, &movie);
    assert_eq!(
        results
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Garden.1999.1080p.WEBRip",
            "Garden.1999.2025.WEB-DL",
            "Track 1"
        ]
    );
}

#[test]
fn subtitle_ranking_prefers_release_fit_then_language_and_download_count() {
    let movie = Item {
        kind: Kind::Movie,
        title: "Voorbeeld Extended".into(),
        stream: "https://example.test/Voorbeeld.1080p.WEB-DL.mkv".into(),
        ..Item::default()
    };
    let mut results = read_opensubtitles(
        &json!({"data": [
            {"attributes":{"language":"nl","release":"Voorbeeld.BluRay","download_count":9999,"files":[{"file_id":1}]}},
            {"attributes":{"language":"nl","release":"Voorbeeld.WEB-DL-v1","download_count":"7","files":[{"file_id":2}]}},
            {"attributes":{"language":"nl","release":"Voorbeeld.WEB-DL-v2","download_count":21,"files":[{"file_id":3}]}},
            {"attributes":{"language":"en","hearing_impaired":true,"release":"Voorbeeld.WEB-DL","download_count":23,"files":[{"file_id":4}]}},
            {"attributes":{"language":"nl","release":"Voorbeeld.Extended.WEB-DL","download_count":1,"files":[{"file_id":5}]}}
        ]}),
        &movie,
    );
    assert!(needs_fallback(&movie, &results[..1]));
    assert!(!needs_fallback(&movie, &results));
    rank(&movie, &mut results);
    let ids: Vec<_> = results
        .iter()
        .map(|subtitle| match &subtitle.download {
            Download::OpenSubtitles(id) => id.as_str(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(ids, ["5", "4", "3", "2", "1"]);
}

#[test]
fn unmarked_movie_keeps_extended_tracks_for_manual_selection_only() {
    let movie = Item {
        title: "Garden Lights 4K (2025) STAGE NAME".into(),
        ..Item::default()
    };
    let files = json!({"subtitles":[{"unpack_files":[
        {"language":"en","hi":true,"format":"srt","url":"/subtitle/1","name":"Garden.Lights.2025.EXTENDED.720p"},
        {"language":"nl","format":"srt","url":"/subtitle/2","name":"Garden.Lights.2025.Directors.Cut.1080p"},
        {"language":"en","hi":true,"format":"srt","url":"/subtitle/3","name":"Garden.Lights.2025.720p"}
    ]}]});
    let mut rows = read_subdl(&files, &movie);
    rank_versions(&movie, &mut rows);
    assert_eq!(rows.len(), 3);
    let [cc, dutch] = shortlist(&movie, &rows);
    assert!(
        matches!(&rows[cc.unwrap()].download, Download::SubDl(url) if url.path() == "/subtitle/3")
    );
    assert!(dutch.is_none());
    assert_eq!(automatic_candidates(&movie, &rows).len(), 1);
    let extended = Item {
        title: "Garden Lights Extended Edition 4K (2025) STAGE NAME".into(),
        ..movie
    };
    let choices = automatic_candidates(&extended, &rows);
    assert_eq!(choices.len(), 1);
    assert!(matches!(&choices[0].download, Download::SubDl(url) if url.path() == "/subtitle/1"));
}

#[test]
fn subtitle_shortlist_keeps_one_compatible_popular_track_per_language() {
    let movie = Item {
        kind: Kind::Movie,
        title: "Beacon Extended".into(),
        stream: "https://example.test/Beacon.Extended.WEB-DL.mkv".into(),
        ..Item::default()
    };
    let row = |id, language, cc, release, downloads| {
        json!({"attributes":{
            "language":language,"hearing_impaired":cc,"release":release,
            "download_count":downloads,"files":[{"file_id":id}]
        }})
    };
    let mut results = read_opensubtitles(
        &json!({"data": [
            row(1, "en", true, "Beacon.Theatrical.WEB-DL", 10000),
            row(2, "en", true, "Beacon.Extended.WEB-DL.A", 20),
            row(3, "en", true, "Beacon.Extended.WEB-DL.B", 200),
            row(4, "en", false, "Beacon.Extended.WEB-DL.C", 20000),
            row(5, "nl", false, "Beacon.Extended.WEB-DL.D", 40),
            row(6, "nl", false, "Beacon.Extended.WEB-DL.E", 400),
        ]}),
        &movie,
    );
    rank(&movie, &mut results);
    let visible = shortlist(&movie, &results).map(|index| {
        results[index.expect("compatible subtitle")]
            .download
            .clone()
    });
    assert_eq!(
        visible,
        [
            Download::OpenSubtitles("3".into()),
            Download::OpenSubtitles("6".into())
        ]
    );
    let automatic = automatic_candidates(&movie, &results);
    assert_eq!(
        automatic
            .into_iter()
            .map(|subtitle| subtitle.download)
            .collect::<Vec<_>>(),
        [
            visible[0].clone(),
            Download::OpenSubtitles("2".into()),
            visible[1].clone()
        ]
    );
}

#[test]
fn manual_versions_keep_distinct_files_with_the_same_label_and_room_for_both_languages() {
    let item = Item {
        kind: Kind::Movie,
        title: "Garden Lights".into(),
        ..Item::default()
    };
    let mut files: Vec<_> = (1..=15)
        .map(|id| {
            json!({"attributes":{
                "language":"en", "hearing_impaired":true, "release":"Shared", "download_count": id,
                "files":[{"file_id":id}]
            }})
        })
        .collect();
    files.extend([
        json!({"attributes":{"language":"en","hearing_impaired":true,"release":"Alias","download_count":90,"files":[{"file_id":15}]}}),
        json!({"attributes":{"language":"en","release":"Plain","files":[{"file_id":16}]}}),
        json!({"attributes":{"language":"nl","release":"Other","files":[{"file_id":17}]}}),
    ]);
    let mut versions = read_opensubtitles(&json!({"data":files}), &item);
    rank_versions(&item, &mut versions);
    let ids = versions
        .iter()
        .map(|row| row.download.clone())
        .collect::<Vec<_>>();
    let expected = (4..=15)
        .rev()
        .chain([17])
        .map(|id| Download::OpenSubtitles(id.to_string()))
        .collect::<Vec<_>>();
    assert_eq!(ids, expected);
    assert_eq!(versions[0].downloads, Some(90));
}

#[test]
fn subtitle_shortlist_rejects_a_conflicting_source_without_an_explicit_cut() {
    let movie = Item {
        kind: Kind::Movie,
        title: "Beacon".into(),
        stream: "https://example.test/Beacon.WEB-DL.mkv".into(),
        ..Item::default()
    };
    let results = read_opensubtitles(
        &json!({"data":[{"attributes":{"language":"en","hearing_impaired":true,
            "release":"Beacon.BluRay","download_count":300,"files":[{"file_id":1}]}}]}),
        &movie,
    );
    assert_eq!(shortlist(&movie, &results), [None, None]);
    assert!(automatic_candidates(&movie, &results).is_empty());
}

#[test]
fn caption_labels_recognize_cc_and_sdh_as_whole_tokens() {
    for label in ["Track (CC)", "Track [cc]", "Track-SDH"] {
        assert!(caption_label(label));
    }
    for label in ["Track", "Track CC1", "Track Access"] {
        assert!(!caption_label(label));
    }
}

#[test]
fn automatic_subtitles_require_the_named_cut_and_keep_other_results_available() {
    let movie = Item {
        kind: Kind::Movie,
        title: "EN - Example Extended (2005)".into(),
        stream: "https://example.test/Example.WEB-DL.mkv".into(),
        ..Item::default()
    };
    let mut candidates = read_opensubtitles(
        &json!({"data": [
            {"attributes":{"language":"nl","release":"Example.WEB-DL","download_count":1000,
                           "files":[{"file_id":1}]}},
            {"attributes":{"language":"nl","release":"Example.Theatrical.WEB-DL",
                           "files":[{"file_id":2}]}},
            {"attributes":{"language":"nl","release":"Example.Extended.BluRay",
                           "files":[{"file_id":3}]}}
        ]}),
        &movie,
    );
    let query = search_url(&movie, None, "");
    assert!(
        query
            .query_pairs()
            .any(|(key, value)| key == "query" && value == "Example")
    );
    assert!(needs_fallback(&movie, &candidates));
    assert!(automatic_candidates(&movie, &candidates).is_empty());
    let mut fallback = read_subdl(
        &json!({"subtitles": [{"unpack_files": [
            {"release_name":"Example.WEB-DL","name":"Example.Extended.srt","format":"srt",
             "language":"EN","hi":true,"url":"/subtitle/1/example"}
        ]}]}),
        &movie,
    );
    let exact = fallback[0].clone();
    assert!(!needs_fallback(&movie, &fallback));
    candidates.append(&mut fallback);
    rank(&movie, &mut candidates);
    assert_eq!(automatic_candidates(&movie, &candidates), [exact]);
    assert_eq!(candidates.len(), 4);

    let movie = Item {
        title: "Example (2005)".into(),
        ..movie
    };
    let standard = automatic_candidates(&movie, &candidates);
    assert_eq!(standard.len(), 1);
    assert_eq!(standard[0].download, Download::OpenSubtitles("1".into()));
    assert_eq!(
        candidates.len(),
        4,
        "keep all versions for manual selection"
    );
}

#[test]
fn movie_hash_uses_the_first_and_last_blocks_and_requires_a_confirmed_result() {
    let mut first = vec![0; MOVIE_HASH_BLOCK];
    let mut last = first.clone();
    first[..8].copy_from_slice(&u64::MAX.to_le_bytes());
    last[8..16].copy_from_slice(&5_u64.to_le_bytes());
    assert_eq!(
        movie_hash(1_048_576, &first, &last).as_deref(),
        Some("0000000000100004")
    );
    assert!(movie_hash(100, &first, &last).is_none());
    assert!(movie_hash(1_048_576, &first[..8], &last).is_none());

    let movie = Item {
        kind: Kind::Movie,
        title: "Example Extended".into(),
        ..Item::default()
    };
    let response = json!({"data": [
        {"attributes":{"language":"nl","moviehash_match":false,"files":[{"file_id":1}]}},
        {"attributes":{"language":"en","hearing_impaired":true,"moviehash_match":true,"files":[{"file_id":2}]}}
    ]});
    assert!(automatic_candidates(&movie, &read_opensubtitles(&response, &movie)).is_empty());
    let matches = automatic_candidates(&movie, &read_opensubtitles_hash(&response, &movie));
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].download, Download::OpenSubtitles("2".into()));
}

#[test]
fn extended_title_rejects_an_explicitly_different_edition_even_with_a_hash() {
    let movie = Item {
        kind: Kind::Movie,
        title: "Example Extended Edition".into(),
        stream: "https://example.test/Example.Theatrical.mkv".into(),
        ..Item::default()
    };
    let matched_by_hash = read_opensubtitles_hash(
        &json!({"data": [
            {"attributes":{"language":"nl","moviehash_match":true,"release":"Example.Extended",
                           "files":[{"file_id":1,"file_name":"Example.Theatrical.srt"}]}},
            {"attributes":{"language":"en","hearing_impaired":true,"moviehash_match":true,
                           "files":[{"file_id":2,"file_name":"English.srt"}]}}
        ]}),
        &movie,
    );
    assert_eq!(
        automatic_candidates(&movie, &matched_by_hash),
        [matched_by_hash[1].clone()]
    );
    assert!(!embedded_matches_edition(&movie, "Dutch Theatrical Cut"));
    assert!(embedded_matches_edition(&movie, "English Extended Edition"));
    assert!(embedded_matches_edition(&movie, "Dutch"));
}

#[test]
fn subtitle_providers_share_a_movie_id_when_title_results_agree() {
    let mut movie = Item {
        kind: Kind::Movie,
        title: "EN - Collection 4 The Example Extended (2005)".into(),
        year: "2005".into(),
        ..Item::default()
    };
    let feature = |id, year| {
        json!({"attributes":{"feature_details":{
            "title":"The Example","imdb_id":id,"year":year,"feature_type":"Movie"
        }}})
    };
    let ambiguous = json!({"data":[feature(123456,2005),feature(654321,2005)]});
    assert_eq!(inferred_movie_imdb(&ambiguous, &movie), None);

    let agreed = json!({"data":[feature(123456,2005),feature(123456,2005),feature(654321,2010)]});
    movie.imdb = inferred_movie_imdb(&agreed, &movie).unwrap();
    let query = search_url(&movie, Some("fixture"), "");
    assert!(
        query
            .query_pairs()
            .any(|(key, value)| key == "imdb_id" && value == "tt0123456")
    );
    assert_eq!(inferred_movie_imdb(&agreed, &movie), None);
}

#[test]
fn subtitle_duration_check_rejects_files_outside_the_video_timeline() {
    let long = "1\n00:05:01,000 --> 00:05:03,000\nHallo.\n";
    let short = "1\n00:00:01,000 --> 00:00:03,000\nHallo.\n";
    assert!(!fits_duration(long, 100.));
    assert!(fits_duration(short, 100.));
    assert!(fits_duration(short, f64::NAN));
    assert!(!fits_duration("geen ondertitels", 100.));
}

#[test]
fn srt_is_converted_to_valid_webvtt_and_offset_is_applied() {
    let track = webvtt("1\r\n00:00:01,100 --> 00:00:02,450\r\nHallo!\r\n", -0.5).unwrap();
    assert_eq!(track, "WEBVTT\n\n00:00:00.600 --> 00:00:01.950\nHallo!\n\n");
}

#[test]
fn movie_preview_uses_allowed_categories_and_keeps_already_visible_titles_first() {
    use webos_iptv_rs::catalog::{lead_with_preview, preview_categories, xtream_movie_preview};
    let categories = json!([
        {"category_id": "7", "category_name": "DE - German"},
        {"category_id": "2", "category_name": "NL - Films"}
    ]);
    let (id, name) = preview_categories(&categories, true).next().unwrap();
    assert_eq!(id, "2");

    let provider_rows = json!([
        {"stream_id": 1, "name": "EN - Outside category", "category_id": 7},
        {"stream_id": 2, "name": "DE - Outside filter", "category_id": 2},
        {"stream_id": 3, "name": "Een film zonder categorie-ID"},
        {"stream_id": 4, "name": "EN - Another film", "category_id": 2},
    ]);
    let source = Source::default();
    let first = xtream_movie_preview(&source, &provider_rows, (&id, &name), true, 1);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, "3");
    assert_eq!(first[0].category, name);
    let full = xtream_catalog(&source, Kind::Movie, &categories, &provider_rows);
    let full = lead_with_preview(full, &first);
    assert_eq!(
        full.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
        ["3", "1", "2", "4"]
    );
}

#[test]
fn movie_links_from_previous_caches_are_still_playable() {
    let movie: Item = serde_json::from_value(json!({
        "kind": "movie", "stream": "https://example.test/movie/fixture/fixture/1.mkv"
    }))
    .unwrap();
    assert_eq!(
        movie.playback_url(&Source::default()).unwrap().path(),
        "/movie/fixture/fixture/1.mkv"
    );
}

#[test]
fn cached_movie_omits_empty_fields_and_keeps_playback_metadata() {
    let item = Item {
        id: "2".into(),
        title: "Film".into(),
        extension: "mp4".into(),
        ..Item::default()
    };
    let value = serde_json::to_value(item).unwrap();
    assert_eq!(
        value,
        json!({"id": "2", "kind": "movie", "title": "Film", "extension": "mp4"})
    );
    let restored: Item = serde_json::from_value(value).unwrap();
    assert_eq!(restored.extension, "mp4");
    assert!(restored.sidecars.is_empty());
}

#[test]
fn guide_tiles_distinguish_a_gap_and_clip_to_the_visible_time_window() {
    fn programme(start_unix: i64, stop_unix: i64) -> guide::Programme {
        guide::Programme {
            channel: "fixture".into(),
            catchup_id: String::new(),
            start: String::new(),
            stop: String::new(),
            title: vec![format!("Programma {start_unix}")],
            category: Vec::new(),
            description: Vec::new(),
            start_unix,
            stop_unix,
        }
    }
    let entries = [programme(10, 50), programme(60, 90)];
    let (current, next) = guide::now_and_next(&entries, 25);
    assert_eq!(current.unwrap().start_unix, 10);
    assert_eq!(next.unwrap().start_unix, 60);
    let (current, next) = guide::now_and_next(&entries, 50);
    assert!(current.is_none());
    assert_eq!(next.unwrap().start_unix, 60);
    assert_eq!(guide::overlap(&entries[0], 30..70), Some((0., 0.5)));
    assert_eq!(guide::overlap(&entries[1], 30..70), Some((0.75, 0.25)));
    assert_eq!(guide::overlap(&entries[0], 50..60), None);

    let cached = serde_json::to_string(&entries[0]).unwrap();
    let restored: guide::Programme = serde_json::from_str(&cached).unwrap();
    assert_eq!((restored.start_unix, restored.stop_unix), (10, 50));
}

#[test]
fn subtitle_bytes_decode_windows_1252_and_utf16_bom() {
    // "Café €5 — één" encoded in Windows-1252.
    let cp1252 = b"Caf\xe9 \x805 \x97 \xe9\xe9n";
    assert_eq!(decode_bytes(cp1252), "Café €5 — één");

    let utf8_bom = b"\xef\xbb\xbfH\xc3\xa9llo";
    assert_eq!(decode_bytes(utf8_bom), "Héllo");

    let utf16_le = [0xff, 0xfe, b'H', 0x00, 0xe9, 0x00];
    assert_eq!(decode_bytes(&utf16_le), "Hé");
}

#[test]
fn subtitle_parser_handles_whitespace_separators_notes_and_ass_tags() {
    let raw = concat!(
        "WEBVTT\n\n",
        "NOTE comment with --> fake arrow\nstill note\n\n",
        "1\n00:00:01,000 --> 00:00:03,000\n{\\an8}Eerste regel\n   \n",
        "2\n00:00:04,000 --> 00:00:06,000\nTweede {gewoon}\n",
        "3\n00:00:07,000 --> 00:00:09,000\n{\\pos(10,20)}Derde\n"
    );
    let converted = webvtt(raw, 0.).expect("valid webvtt");
    assert!(!converted.contains("NOTE"));
    assert!(!converted.contains("{\\an8}"));
    assert!(!converted.contains("{\\pos"));
    assert!(converted.contains("00:00:01.000 --> 00:00:03.000\nEerste regel\n"));
    assert!(converted.contains("00:00:04.000 --> 00:00:06.000\nTweede {gewoon}\n"));
    assert!(converted.contains("00:00:07.000 --> 00:00:09.000\nDerde\n"));
}

#[test]
fn playlist_handles_case_insensitive_attributes_extgrp_and_relative_logos() {
    let base = Url::parse("https://example.test/lists/main.m3u").unwrap();
    let data = concat!(
        "#EXTM3U URL-TVG=\"epg.xml\"\n",
        "#EXTINF:-1 TVG-ID=\"ch1\" TVG-LOGO=\"logos/one.png\",Zender Een\n",
        "#EXTGRP:NL Nieuws\n",
        "live/one.m3u8\n",
        "#EXTINF:-1 GROUP-TITLE=\"Sport\" TVG-LOGO=\"https://cdn.example.test/two.png\",Zender Twee\n",
        "#EXTGRP:Ignored\n",
        "live/two.m3u8\n"
    );
    let items = playlist::parse(data, &base);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].epg_id, "ch1");
    assert_eq!(items[0].category, "NL Nieuws");
    assert_eq!(items[0].poster, "https://example.test/lists/logos/one.png");
    assert_eq!(items[1].category, "Sport");
    assert_eq!(items[1].poster, "https://cdn.example.test/two.png");
    assert_eq!(
        playlist::guide_url(data, &base).unwrap().as_str(),
        "https://example.test/lists/epg.xml"
    );
}

#[test]
fn guide_supports_compact_timestamps_and_gzip_headers() {
    let expected = guide::unix_time("20261207200000 +0100").unwrap();
    assert_eq!(guide::unix_time("20261207200000+0100"), Some(expected));
    assert_eq!(guide::unix_time("202612072000 +0100"), Some(expected));
    assert_eq!(guide::unix_time("20261207190000Z"), Some(expected));
    assert_eq!(guide::unix_time("202612071900Z"), Some(expected));

    let programmes = guide::parse(
        r#"<tv>
        <programme start="20261207190000Z" stop="20261207200000Z" channel="c1"><title>Actueel</title></programme>
        <programme start="20250101000000Z" stop="20250101010000Z" channel="c1"><title>Oud</title></programme>
        </tv>"#,
        expected - 60,
        expected + 7200,
    )
    .unwrap();
    assert_eq!(programmes.len(), 1);
    assert_eq!(programmes[0].name(), "Actueel");

    // Minimal RFC 1952 gzip header with FEXTRA + FNAME + FCOMMENT + FHCRC.
    let mut gz = vec![0x1f, 0x8b, 0x08, 0x1e, 0, 0, 0, 0, 0, 255];
    gz.extend_from_slice(&[2, 0, b'a', b'b']); // FEXTRA
    gz.extend_from_slice(b"guide.xml\0"); // FNAME
    gz.extend_from_slice(b"note\0"); // FCOMMENT
    gz.extend_from_slice(&[0x12, 0x34]); // FHCRC
    gz.extend_from_slice(b"DEFLATE"); // payload
    gz.extend_from_slice(&[0; 8]); // trailer
    assert_eq!(guide::gzip_deflate_payload(&gz), Some(&b"DEFLATE"[..]));
    assert_eq!(guide::gzip_deflate_payload(b"<tv></tv>"), None);
}

#[test]
fn series_details_extract_rich_explanation_seasons_and_episode_metadata() {
    use webos_iptv_rs::catalog;
    let source = catalog::Source {
        server: "https://iptv.example.test".into(),
        username: "demo".into(),
        password: "secret".into(),
        ..catalog::Source::default()
    };
    let mut series = catalog::Item {
        id: "77".into(),
        kind: catalog::Kind::Series,
        title: "Noorderlicht".into(),
        ..catalog::Item::default()
    };
    let payload: serde_json::Value = serde_json::from_str(
        r#"{
            "info": {
                "plot": "Een groep onderzoekers ontdekt een geheim signaal boven de poolcirkel.",
                "cast": "Eva Jansen, Bram de Vries",
                "director": "Sanne Bakker",
                "genre": "Drama, Thriller",
                "rating": "8.6",
                "episode_run_time": "48",
                "releaseDate": "2024-11-10",
                "backdrop_path": ["https://cdn.example.test/bg.jpg"]
            },
            "seasons": [
                {"season_number": 1, "overview": "De expeditie vertrekt richting Spitsbergen."}
            ],
            "episodes": {
                "1": [
                    {
                        "id": "701",
                        "episode_num": "1",
                        "title": "Het Signaal",
                        "container_extension": "mp4",
                        "info": {
                            "plot": "Op de eerste nacht valt de verbinding met het vasteland uit.",
                            "duration": "00:48:15"
                        }
                    }
                ]
            }
        }"#,
    )
    .unwrap();
    let overviews = catalog::merge_series_details(&mut series, &payload);
    assert_eq!(
        series.plot,
        "Een groep onderzoekers ontdekt een geheim signaal boven de poolcirkel."
    );
    assert_eq!(series.cast, "Eva Jansen, Bram de Vries");
    assert_eq!(series.director, "Sanne Bakker");
    assert_eq!(series.rating, "8.6");
    assert_eq!(catalog::format_duration(&series.duration), "48 min");
    assert_eq!(series.backdrop, "https://cdn.example.test/bg.jpg");
    assert_eq!(
        overviews.get(&1).map(String::as_str),
        Some("De expeditie vertrekt richting Spitsbergen.")
    );
    let episodes = catalog::xtream_episodes(&source, &series, &payload);
    assert_eq!(episodes.len(), 1);
    assert_eq!(
        episodes[0].plot,
        "Op de eerste nacht valt de verbinding met het vasteland uit."
    );
    assert_eq!(catalog::format_duration(&episodes[0].duration), "48 min");
    assert_eq!(catalog::rating_tenths("8.6"), Some(86));
    assert_eq!(catalog::rating_tenths("86%"), Some(86));
    assert_eq!(catalog::format_duration("02:05:00"), "2 u 05 min");
}

#[test]
fn single_parse_can_check_duration_and_retime_a_large_unsorted_track() {
    use webos_iptv_rs::{subtitles::ParsedSubtitles, sync::Timing};
    let mut body = String::new();
    for index in (0..3000).rev() {
        let minutes = index / 60;
        let seconds = index % 60;
        body.push_str(&format!("00:{minutes:02}:{seconds:02},000 --> 00:{minutes:02}:{seconds:02},750\nLine {index}\n\n"));
    }
    let track = ParsedSubtitles::parse(&body);
    assert!(!track.fits_duration(300.));
    assert!(track.fits_duration(3000.));
    let vtt = track.retime(Timing::default(), &[]).unwrap();
    assert!(vtt.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:00.750\nLine 0\n\n"));
    assert!(vtt.ends_with("Line 2999\n\n"));
    assert_eq!(vtt.matches(" --> ").count(), 3000);
}
