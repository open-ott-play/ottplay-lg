//! Owned operator media HTTP traversal. Every leaf becomes a native catalogue
//! row; folders become categories. No provider code, webview or file import.
use super::{CatalogEntry, MediaLocator, ProviderHttp, ProviderProfile, Request, ott};
use ott::operator_media as data;
use plx_shared_core::operators::vod;
use serde_json::{Value, json};
use std::collections::{BTreeSet, VecDeque};

const REQUESTS: usize = 512;
const DEPTH: usize = 32;
struct Task {
    url: String,
    path: Vec<String>,
    ancestors: Vec<String>,
    root: bool,
}
fn bounded_queue(tasks: &VecDeque<Task>) -> Result<(), &'static str> {
    let mut bytes = 0usize;
    if tasks.len() > REQUESTS {
        return Err("Operator media pending folders exceed limit");
    }
    for task in tasks {
        if task.path.len() > DEPTH || task.path.iter().map(String::len).sum::<usize>() > 8192 {
            return Err("Operator media folder path exceeds limit");
        }
        bytes = bytes.saturating_add(task.url.len() + 128);
        for part in task.path.iter().chain(&task.ancestors) {
            bytes = bytes.saturating_add(part.len() + 32);
        }
        if bytes > 4 * 1024 * 1024 {
            return Err("Operator media pending folders exceed limit");
        }
    }
    Ok(())
}
fn scalar(value: &Value) -> String {
    data::scalar(value).map(str::to_owned).unwrap_or_default()
}
fn title(value: &Value) -> Result<String, &'static str> {
    let value = data::prose(&scalar(value)).map_err(|_| "Invalid operator media title")?;
    if value.len() > 1024 {
        return Err("Operator media title exceeds limit");
    }
    Ok(if value.trim().is_empty() {
        "?".into()
    } else {
        value
    })
}
fn location(base: &str, value: &Value) -> Result<String, &'static str> {
    ott::resolve_http_url(base, &scalar(value)).ok_or("Invalid operator media address")
}
fn next_url(value: &Value) -> Option<&Value> {
    let value = value.get("items").filter(|v| !v.is_null()).unwrap_or(value);
    value
        .get("next_page_url")
        .filter(|v| data::scalar(v).is_some_and(|s| !s.is_empty()))
}
fn fetched(
    id: &str,
    mac: &str,
    target: &str,
    http: &mut dyn ProviderHttp,
) -> Result<(Value, Option<String>), &'static str> {
    if http.cancelled() {
        return Err("Provider request cancelled");
    }
    let url = vod::request(id, target, mac).map_err(|_| "Invalid operator media request")?;
    let response = http.request(&Request {
        url,
        headers: vec!["User-Agent: Mozilla/5.0".into()],
        body: None,
    })?;
    if http.cancelled() {
        return Err("Provider request cancelled");
    }
    if !(200..300).contains(&response.status) || response.body.len() > ott::MAX_CATALOG_BYTES {
        return Err("Operator media request failed or exceeds limit");
    }
    let text = std::str::from_utf8(&response.body).map_err(|_| "Invalid operator media text")?;
    let content = vod::content(text).map_err(|_| "Invalid operator media envelope")?;
    if content.format == "M3U" {
        let rows = vod::playlist(&content.text).map_err(|_| "Invalid operator media playlist")?;
        let records = rows
            .into_iter()
            .map(
                |row| json!({"title":row["name"],"stream_url":row["url"],"logo_30x30":row["logo"]}),
            )
            .collect::<Vec<_>>();
        return Ok((json!({"name":"?","records":records}), None));
    }
    let source = if content.format == "XML" {
        data::xml(&content.text).map_err(|_| "Invalid operator media XML")?
    } else {
        serde_json::from_str(&content.text).map_err(|_| "Invalid operator media JSON")?
    };
    let next = next_url(&source)
        .map(|value| location(target, value))
        .transpose()?;
    let catalog = vod::catalog(&source, "").map_err(|_| "Invalid operator media catalogue")?;
    Ok((catalog, next))
}
fn description(row: &Value) -> Result<String, &'static str> {
    data::prose(&scalar(&row["description"])).map_err(|_| "Invalid operator media description")
}

pub(super) fn visit(
    profile: &ProviderProfile,
    id: ott::OperatorId,
    http: &mut dyn ProviderHttp,
    emit: &mut dyn FnMut(Vec<CatalogEntry>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    if !matches!(id.canonical_id(), "antifriz" | "kb-team") {
        return Err("Unsupported operator media provider");
    }
    let config = ott::operators::Config::parse(id, &profile.source)
        .map_err(|_| "Invalid operator media profile")?;
    let root = vod::root(id.canonical_id(), "", &config.username)
        .map_err(|_| "Invalid operator media root")?;
    let root = ott::http_url(&root).ok_or("Invalid operator media root")?;
    let mut tasks = VecDeque::from([Task {
        url: root,
        path: Vec::new(),
        ancestors: Vec::new(),
        root: true,
    }]);
    let mut seen = BTreeSet::new();
    let mut leaves = BTreeSet::new();
    let mut requests = 0;
    let mut count = 0;
    let mut bytes = 0usize;
    while let Some(task) = tasks.pop_front() {
        if http.cancelled() {
            return Err("Provider request cancelled");
        }
        requests += 1;
        if requests > REQUESTS || task.path.len() > DEPTH {
            return Err("Operator media traversal exceeds limit");
        }
        let key = (task.url.clone(), task.path.clone());
        if task.ancestors.contains(&task.url) {
            return Err("Operator media folder cycle");
        }
        if !seen.insert(key) {
            continue;
        }
        let (catalog, next) = fetched(id.canonical_id(), &config.mac, &task.url, http)?;
        let mut path = task.path;
        if task.root {
            let name = title(&catalog["name"])?;
            path.push(if name == "?" { id.name().into() } else { name });
        }
        let mut ancestry = task.ancestors;
        ancestry.push(task.url.clone());
        let mut output = Vec::new();
        for row in data::record_rows(&catalog).map_err(|_| "Invalid operator media records")? {
            if http.cancelled() {
                return Err("Provider request cancelled");
            }
            let label = title(&row["title"])?;
            if data::scalar(&row["playlist_url"]).is_some_and(|s| !s.is_empty()) {
                let url = location(&task.url, &row["playlist_url"])?;
                if next.as_ref() == Some(&url) && label == "..." {
                    continue;
                }
                let mut folder = path.clone();
                folder.push(label);
                tasks.push_back(Task {
                    url,
                    path: folder,
                    ancestors: ancestry.clone(),
                    root: false,
                });
                bounded_queue(&tasks)?;
                continue;
            }
            let urls = match &row["stream_url"] {
                Value::Array(values) => values.iter().collect::<Vec<_>>(),
                value if data::scalar(value).is_some_and(|s| !s.is_empty()) => vec![value],
                _ => continue,
            };
            if urls.len() > 32 {
                return Err("Operator media variants exceed limit");
            }
            for (variant, value) in urls.iter().enumerate() {
                let url = location(&task.url, value)?;
                let category = path.join(" / ");
                if category.len() > 8192 {
                    return Err("Operator media folder path exceeds limit");
                }
                let identity = ott::favorites_wire::hash(
                    format!("{}\0{}\0{}", profile.id, category, url).as_bytes(),
                );
                if !leaves.insert(identity.clone()) {
                    continue;
                }
                let description = description(row)?;
                let poster = data::scalar(&row["logo_30x30"])
                    .filter(|url| !url.trim().is_empty())
                    .and_then(|url| ott::resolve_http_url(&task.url, url))
                    .or_else(|| {
                        data::description_image(&scalar(&row["description"]))
                            .and_then(|url| ott::resolve_http_url(&task.url, &url))
                    })
                    .unwrap_or_default();
                let name = if urls.len() > 1 {
                    format!("{label} [{}]", variant + 1)
                } else {
                    label.clone()
                };
                if name.len() > 1024 {
                    return Err("Operator media title exceeds limit");
                }
                // The owned helper wire does not define duration units. Native
                // media inspection supplies the timeline rather than guessing.
                let duration = None;
                bytes = bytes
                    .checked_add(
                        name.len()
                            + category.len()
                            + description.len()
                            + poster.len()
                            + url.len()
                            + identity.len()
                            + 128,
                    )
                    .ok_or("Operator media catalogue exceeds limit")?;
                count += 1;
                if count > ott::MAX_CATALOG_ENTRIES || bytes > ott::MAX_CATALOG_MODEL_BYTES {
                    return Err("Operator media catalogue exceeds limit");
                }
                output.push(CatalogEntry {
                    id: identity.clone(),
                    title: name,
                    category,
                    description: description.clone(),
                    synopsis: ott::SynopsisSpan::new(&description, 0),
                    poster,
                    media: MediaLocator::Http { url },
                    duration_ms: duration,
                    provider_id: Some(identity),
                    provider_id_field: Some("operator-media".into()),
                    live: None,
                });
                if output.len() >= 64 {
                    emit(std::mem::take(&mut output))?;
                }
            }
        }
        if !output.is_empty() {
            emit(output)?;
        }
        if let Some(url) = next {
            tasks.push_front(Task {
                url,
                path,
                ancestors: ancestry,
                root: false,
            });
            bounded_queue(&tasks)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Response;
    use super::*;
    struct Http {
        replies: VecDeque<Vec<u8>>,
        urls: Vec<String>,
        cancel: bool,
    }
    impl ProviderHttp for Http {
        fn request(&mut self, request: &Request) -> Result<Response, &'static str> {
            self.urls.push(request.url.clone());
            Ok(Response {
                status: 200,
                body: self
                    .replies
                    .pop_front()
                    .ok_or("Unexpected fixture request")?,
            })
        }
        fn cancelled(&self) -> bool {
            self.cancel
        }
    }
    fn profile() -> ProviderProfile {
        ProviderProfile {
            id: "af-1".into(),
            name: "Antifriz".into(),
            kind: ott::ProviderKind::Operator(ott::OperatorId::Antifriz),
            source: r#"{"username":"fixture-key","mac":"00:11:22:33:44:55"}"#.into(),
            source_alias: String::new(),
            enabled: true,
        }
    }
    #[test]
    fn folder_and_next_page_traversal_publish_linear_vod_rows_with_full_metadata() {
        let mut http=Http{replies:VecDeque::from([
            br#"<?xml version="1.0"?><items><playlist_name>Library</playlist_name><channel><title>Comedy</title><playlist_url>/comedy.xml</playlist_url></channel><channel><title>Direct</title><stream_url>https://media.invalid/direct.mp4</stream_url></channel><next_page_url>/page2.json</next_page_url></items>"#.to_vec(),
            br#"{"items":{"playlist_name":"ignored page title","channel":{"title":"Second","stream_url":"https://media.invalid/two.mp4"}}}"#.to_vec(),
            br#"<?xml version="1.0"?><items><playlist_name>Comedy</playlist_name><channel><title>Episode 1</title><description><![CDATA[<b>Full first sentence.</b><br/>Second sentence remains.]]></description><logo_30x30>https://images.invalid/poster.jpg</logo_30x30><stream_url>https://media.invalid/episode.mp4</stream_url><stream_url>https://media.invalid/episode-hd.mp4</stream_url></channel></items>"#.to_vec()
        ]),urls:Vec::new(),cancel:false};
        let mut rows = Vec::new();
        visit(
            &profile(),
            ott::OperatorId::Antifriz,
            &mut http,
            &mut |batch| {
                rows.extend(batch);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].category, "Library");
        assert_eq!(rows[1].category, "Library");
        assert!(rows[0].poster.is_empty());
        assert_eq!(rows[2].category, "Library / Comedy");
        assert_eq!(
            rows[2].description,
            "Full first sentence.\nSecond sentence remains."
        );
        assert_eq!(rows[2].poster, "https://images.invalid:443/poster.jpg");
        assert!(
            rows.iter().all(|row| row.live.is_none()
                && row.provider_id_field.as_deref() == Some("operator-media"))
        );
        assert_ne!(rows[2].id, rows[3].id);
        assert_eq!(http.urls.len(), 3);
        assert!(
            http.urls
                .iter()
                .all(|url| url.contains("box_client=ott-foss") && url.contains("box_mac=00:11"))
        );
    }
    #[test]
    fn cycles_untrusted_locations_and_cancellation_fail_without_followup_io() {
        let p = profile();
        for body in [
            r#"{"items":{"channel":{"title":"Loop","playlist_url":"/fixture-key.xml"}}}"#,
            r#"{"items":{"channel":{"title":"Unsafe","stream_url":"file:///private/video.mp4"}}}"#,
            r#"<?xml version="1.0"?><!DOCTYPE items SYSTEM "https://outside.invalid/entity"><items/>"#,
        ] {
            let mut http = Http {
                replies: VecDeque::from([body.as_bytes().to_vec()]),
                urls: Vec::new(),
                cancel: false,
            };
            assert!(visit(&p, ott::OperatorId::Antifriz, &mut http, &mut |_| Ok(())).is_err());
            assert_eq!(http.urls.len(), 1);
        }
        let mut http = Http {
            replies: VecDeque::new(),
            urls: Vec::new(),
            cancel: true,
        };
        assert!(visit(&p, ott::OperatorId::Antifriz, &mut http, &mut |_| Ok(())).is_err());
        assert!(http.urls.is_empty());
    }
    #[test]
    fn pending_folder_memory_is_bounded_independently_of_response_limit() {
        let mut tasks = VecDeque::new();
        for _ in 0..32 {
            tasks.push_back(Task {
                url: "https://catalog.invalid/list".into(),
                path: vec!["Folder".into()],
                ancestors: vec!["x".repeat(8192); 32],
                root: false,
            });
        }
        assert!(bounded_queue(&tasks).is_err());
    }
    #[test]
    fn m3u_media_remains_vod_and_does_not_inherit_tv_epg_classification() {
        let mut http = Http {
            replies: VecDeque::from([
                b"#EXTM3U\n#EXTINF:-1,Movie\nhttps://media.invalid/movie.mp4\n".to_vec(),
            ]),
            urls: Vec::new(),
            cancel: false,
        };
        let mut rows = Vec::new();
        visit(
            &profile(),
            ott::OperatorId::Antifriz,
            &mut http,
            &mut |batch| {
                rows.extend(batch);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].duration_ms.is_none() && rows[0].live.is_none());
        assert_eq!(rows[0].title, "Movie");
    }
}
