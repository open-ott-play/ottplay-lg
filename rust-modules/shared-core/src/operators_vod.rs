//! Canonical owned operator media envelopes; decoding/transport remain native.
use super::{Error, url, with_planner};
use serde::Deserialize;
use serde_json::{Value, json};

fn profile(id: &str) -> Result<(), Error> {
    if matches!(id, "antifriz" | "kb-team") {
        Ok(())
    } else {
        Err(Error::InvalidInput)
    }
}
pub fn root(id: &str, target: &str, key: &str) -> Result<String, Error> {
    profile(id)?;
    url(with_planner(|p| {
        p.operator_call("operatorVodRoot", json!([id, target, key]))
    })?)
}
pub fn request(id: &str, target: &str, mac: &str) -> Result<String, Error> {
    profile(id)?;
    url(with_planner(|p| {
        p.operator_call("operatorVodUrl", json!([id, target, mac]))
    })?)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    pub format: String,
    pub text: String,
}
pub fn content(text: &str) -> Result<Content, Error> {
    let value = with_planner(|p| p.operator_call("operatorVodContent", json!([text])))?;
    let value: Content = serde_json::from_value(value).map_err(|_| Error::InvalidResult)?;
    if !matches!(value.format.as_str(), "XML" | "JSON" | "M3U") {
        return Err(Error::InvalidResult);
    }
    Ok(value)
}
pub fn catalog(input: &Value, previous: &str) -> Result<Value, Error> {
    let value = with_planner(|p| p.operator_call("operatorVodCatalog", json!([input, previous])))?;
    if !value["records"].is_array() {
        return Err(Error::InvalidResult);
    }
    Ok(value)
}
pub fn playlist(text: &str) -> Result<Vec<Value>, Error> {
    let value = with_planner(|p| p.operator_call("parsePlaylistMedia", json!([text])))?;
    serde_json::from_value(value).map_err(|_| Error::InvalidResult)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_media_root_query_and_singleton_catalogue_match_owned_foss_helper() {
        assert_eq!(
            root("antifriz", "", "fixture-key").unwrap(),
            "http://media.af-play.com/fixture-key.xml"
        );
        assert_eq!(root("kb-team", "", "").unwrap(), "http://89.163.215.125");
        assert_eq!(
            request("kb-team", "https://catalog.invalid/list?x=1", "001122").unwrap(),
            "https://catalog.invalid/list?x=1&box_client=ott-play&box_mac=001122"
        );
        let data=catalog(&json!({"items":{"playlist_name":"Films","channel":{"title":"One","stream_url":"https://media.invalid/one.mp4"},"next_page_url":"/page2.xml"}}),"").unwrap();
        assert_eq!(data["records"].as_array().unwrap().len(), 2);
        assert_eq!(data["records"][1]["playlist_url"], "/page2.xml");
        assert_eq!(
            content("preamble<?xml version='1.0'?><items/>")
                .unwrap()
                .format,
            "XML"
        );
        assert!(root("unregistered", "", "").is_err());
    }
}
