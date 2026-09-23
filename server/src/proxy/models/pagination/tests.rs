use super::super::projection::GeminiMethod;
use super::*;

fn views(ids: &[&str]) -> Vec<CatalogModelView> {
    ids.iter()
        .map(|id| CatalogModelView {
            id: (*id).to_owned(),
            owned_by: "operator".to_owned(),
            gemini_methods: vec![GeminiMethod::GenerateContent],
        })
        .collect()
}

fn ids(page: &ListPage) -> Vec<&str> {
    let models = match page {
        ListPage::Openai { models }
        | ListPage::Anthropic { models, .. }
        | ListPage::Gemini { models, .. } => models,
    };
    models.iter().map(|model| model.id.as_str()).collect()
}

fn options(protocol: DownstreamProtocol, raw: &str) -> Result<ListOptions, PaginationError> {
    ListOptions::parse(protocol, &ProxyQuery::parse(raw).unwrap())
}

#[test]
fn downstream_api_pagination_options_follow_native_defaults_and_numeric_bounds() {
    assert_eq!(
        options(DownstreamProtocol::Openai, "limit=0&pageSize=bad&limit=0"),
        Ok(ListOptions::Openai)
    );
    assert_eq!(
        ids(&paginate_models(&views(&["b", "a"]), ListOptions::Openai, 7).unwrap()),
        ["a", "b"],
    );
    assert_eq!(
        options(DownstreamProtocol::Responses, "pageToken=bad"),
        Ok(ListOptions::Openai)
    );
    assert_eq!(
        options(DownstreamProtocol::Anthropic, ""),
        Ok(ListOptions::Anthropic {
            limit: 20,
            cursor: None
        })
    );
    assert_eq!(
        options(DownstreamProtocol::Gemini, "alt=json"),
        Ok(ListOptions::Gemini {
            page_size: 50,
            page_token: None
        })
    );
    assert_eq!(
        options(DownstreamProtocol::Anthropic, "limit=1000"),
        Ok(ListOptions::Anthropic {
            limit: 1000,
            cursor: None
        })
    );
    assert_eq!(
        options(DownstreamProtocol::Gemini, "pageSize=1001"),
        Ok(ListOptions::Gemini {
            page_size: 1000,
            page_token: None
        })
    );
    for raw in [
        "limit=0",
        "limit=-1",
        "limit=1.0",
        "limit=",
        "limit=1001",
        "limit=18446744073709551616",
        "limit=1&limit=1",
        "after_id=",
        "before_id=",
        "after_id=a&after_id=a",
        "before_id=a&before_id=a",
        "before_id=a&after_id=b",
    ] {
        assert!(
            options(DownstreamProtocol::Anthropic, raw).is_err(),
            "{raw}"
        );
    }
    for raw in [
        "pageSize=0",
        "pageSize=-1",
        "pageSize=1.0",
        "pageSize=",
        "pageSize=18446744073709551616",
        "pageSize=1&pageSize=1",
        "pageToken=",
        "pageToken=x&pageToken=x",
    ] {
        assert!(options(DownstreamProtocol::Gemini, raw).is_err(), "{raw}");
    }
}

#[test]
fn downstream_api_pagination_anthropic_before_after_and_empty_pages_match_contract() {
    let directory = views(&["e", "c", "a", "d", "b"]);
    for (raw, expected, expected_more) in [
        ("limit=1", vec!["a"], true),
        ("limit=2", vec!["a", "b"], true),
        ("limit=2&after_id=b", vec!["c", "d"], true),
        ("limit=2&after_id=d", vec!["e"], false),
        ("limit=2&before_id=d", vec!["b", "c"], true),
        ("limit=2&before_id=a", vec![], false),
    ] {
        let page = paginate_models(
            &directory,
            options(DownstreamProtocol::Anthropic, raw).unwrap(),
            7,
        )
        .unwrap();
        assert_eq!(ids(&page), expected, "{raw}");
        let ListPage::Anthropic {
            has_more,
            first_id,
            last_id,
            ..
        } = page
        else {
            unreachable!()
        };
        assert_eq!(has_more, expected_more, "{raw}");
        assert_eq!(first_id.as_deref(), expected.first().copied(), "{raw}");
        assert_eq!(last_id.as_deref(), expected.last().copied(), "{raw}");
    }
    let empty =
        paginate_models(&[], options(DownstreamProtocol::Anthropic, "").unwrap(), 7).unwrap();
    assert_eq!(ids(&empty), Vec::<&str>::new());
    let ListPage::Anthropic {
        has_more,
        first_id,
        last_id,
        ..
    } = empty
    else {
        unreachable!()
    };
    assert!(!has_more);
    assert_eq!(first_id, None);
    assert_eq!(last_id, None);
    for raw in ["after_id=hidden", "before_id=missing"] {
        assert_eq!(
            paginate_models(
                &directory,
                options(DownstreamProtocol::Anthropic, raw).unwrap(),
                7
            ),
            Err(PaginationError::InvalidCursor),
        );
    }
}

#[test]
fn downstream_api_pagination_gemini_loops_to_terminal_page_without_duplicates() {
    let directory = views(&["d", "a", "e", "b", "c"]);
    let mut token = None;
    let mut collected = Vec::new();
    for page_number in 0..3 {
        let raw = token.as_ref().map_or_else(
            || "pageSize=2&alt=json".to_owned(),
            |token| format!("pageSize=2&pageToken={token}"),
        );
        let page = paginate_models(
            &directory,
            options(DownstreamProtocol::Gemini, &raw).unwrap(),
            42,
        )
        .unwrap();
        collected.extend(ids(&page).into_iter().map(ToOwned::to_owned));
        let ListPage::Gemini {
            next_page_token, ..
        } = page
        else {
            unreachable!()
        };
        if page_number < 2 {
            let next = next_page_token
                .as_ref()
                .expect("non-terminal page must have token");
            assert!(!next.contains("secret"));
            assert!(!next.contains('/'));
            assert!(!next.contains('='));
            let decoded = decode_page_token(next).unwrap();
            assert_eq!(decoded.page_size, 2);
            assert_eq!(decoded.v, 1);
        } else {
            assert_eq!(next_page_token, None);
        }
        token = next_page_token;
    }
    assert_eq!(collected, ["a", "b", "c", "d", "e"]);
    let empty = paginate_models(&[], options(DownstreamProtocol::Gemini, "").unwrap(), 42).unwrap();
    assert_eq!(ids(&empty), Vec::<&str>::new());
    assert!(matches!(
        empty,
        ListPage::Gemini {
            next_page_token: None,
            ..
        }
    ));
}

#[test]
fn downstream_api_pagination_gemini_token_binds_key_page_size_and_visible_objects() {
    let directory = views(&["a", "b", "c"]);
    let first = paginate_models(
        &directory,
        options(DownstreamProtocol::Gemini, "pageSize=1").unwrap(),
        7,
    )
    .unwrap();
    let ListPage::Gemini {
        next_page_token: Some(token),
        ..
    } = first
    else {
        unreachable!()
    };
    let continued = options(
        DownstreamProtocol::Gemini,
        &format!("pageSize=1&pageToken={token}"),
    )
    .unwrap();
    assert_eq!(
        ids(&paginate_models(&directory, continued.clone(), 7).unwrap()),
        ["b"]
    );
    assert_eq!(
        paginate_models(&directory, continued.clone(), 8),
        Err(PaginationError::StalePageToken)
    );
    assert_eq!(
        paginate_models(
            &directory,
            options(
                DownstreamProtocol::Gemini,
                &format!("pageSize=2&pageToken={token}")
            )
            .unwrap(),
            7
        ),
        Err(PaginationError::StalePageToken)
    );
    assert_eq!(
        paginate_models(&views(&["a", "c"]), continued.clone(), 7),
        Err(PaginationError::StalePageToken)
    );
    assert_eq!(
        paginate_models(&views(&["renamed", "b", "c"]), continued.clone(), 7),
        Err(PaginationError::StalePageToken)
    );
    let mut changed_methods = directory.clone();
    changed_methods[1]
        .gemini_methods
        .push(GeminiMethod::CountTokens);
    assert_eq!(
        paginate_models(&changed_methods, continued, 7),
        Err(PaginationError::StalePageToken)
    );
}

#[test]
fn downstream_api_pagination_gemini_hash_uses_fixed_sorted_public_objects() {
    let directory = views(&["a"]);
    let canonical = br#"["gemini-models-v1",7,[{"name":"models/a","baseModelId":"a","version":"unknown","displayName":"a","supportedGenerationMethods":["generateContent"]}]]"#;
    assert_eq!(
        current_view_hash(7, &directory),
        format!("{:x}", Sha256::digest(canonical))
    );

    let large = (0..1002)
        .map(|index| CatalogModelView {
            id: format!("m{index:04}"),
            owned_by: "operator".to_owned(),
            gemini_methods: Vec::new(),
        })
        .collect::<Vec<_>>();
    let first = paginate_models(
        &large,
        options(DownstreamProtocol::Gemini, "pageSize=1001").unwrap(),
        7,
    )
    .unwrap();
    let ListPage::Gemini {
        models,
        next_page_token: Some(token),
    } = first
    else {
        unreachable!()
    };
    assert_eq!(models.len(), 1000);
    assert_eq!(decode_page_token(&token).unwrap().page_size, 1000);
    let continued = options(
        DownstreamProtocol::Gemini,
        &format!("pageSize=1002&pageToken={token}"),
    )
    .unwrap();
    let last = paginate_models(&large, continued, 7).unwrap();
    assert_eq!(ids(&last), ["m1000", "m1001"]);
    assert!(matches!(
        last,
        ListPage::Gemini {
            next_page_token: None,
            ..
        }
    ));
}

#[test]
fn downstream_api_pagination_gemini_rejects_malformed_or_unknown_version_token() {
    let directory = views(&["a", "b"]);
    for value in [
        "%%%".to_owned(),
        URL_SAFE_NO_PAD.encode(br#"{"v":2,"after_id":"a","page_size":1,"view_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#),
        URL_SAFE_NO_PAD.encode(br#"{"v":1,"after_id":"","page_size":1,"view_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#),
        URL_SAFE_NO_PAD.encode(br#"{"v":1,"after_id":"a","page_size":1,"view_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","extra":1}"#),
        URL_SAFE_NO_PAD.encode(br#"{"v":"1","after_id":"a","page_size":1,"view_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#),
    ] {
        let options = ListOptions::Gemini {page_size:1,page_token:Some(value)};
        assert_eq!(paginate_models(&directory, options, 7), Err(PaginationError::InvalidCursor));
    }
}
