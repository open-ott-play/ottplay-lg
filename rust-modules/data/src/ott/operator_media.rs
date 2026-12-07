//! Bounded native XML projection for the owned operator media catalogue.
//! This decodes data only: no DTD, entities beyond XML scalars, DOM or IO.
use super::{CatalogError, MAX_CATALOG_BYTES, MAX_CATALOG_ENTRIES, MAX_METADATA_BYTES};
use serde_json::{Map, Value};

const DEPTH: usize = 32;
const NODES: usize = 100_000;

struct Node {
    name: String,
    fields: Map<String, Value>,
    text: String,
}
impl Node {
    fn value(mut self) -> Value {
        if self.fields.is_empty() {
            if self.text.is_empty() {
                Value::Null
            } else {
                Value::String(self.text)
            }
        } else {
            if !self.text.trim().is_empty() {
                self.fields.insert("#text".into(), Value::String(self.text));
            }
            Value::Object(self.fields)
        }
    }
    fn append(&mut self, name: String, value: Value) {
        match self.fields.entry(name) {
            serde_json::map::Entry::Vacant(entry) => {
                entry.insert(value);
            }
            serde_json::map::Entry::Occupied(mut entry) => {
                if let Value::Array(rows) = entry.get_mut() {
                    rows.push(value);
                } else {
                    let first = entry.insert(Value::Null);
                    entry.insert(Value::Array(vec![first, value]));
                }
            }
        }
    }
}
fn name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphabetic()
                || b == b'_'
                || (i > 0 && (b.is_ascii_digit() || b"-.:".contains(&b)))
        })
}
fn tag_end(rest: &str) -> Result<usize, CatalogError> {
    let mut quote = None;
    for (index, byte) in rest.bytes().enumerate() {
        if let Some(current) = quote {
            if byte == current {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Ok(index);
        }
        if index > super::MAX_CATALOG_LINE_BYTES {
            return Err(CatalogError::LimitExceeded);
        }
    }
    Err(CatalogError::Truncated)
}
fn close(stack: &mut Vec<Node>, output: &mut Option<Value>) -> Result<(), CatalogError> {
    let node = stack.pop().ok_or(CatalogError::InvalidFormat)?;
    let key = node.name.clone();
    let value = node.value();
    if let Some(parent) = stack.last_mut() {
        parent.append(key, value);
    } else if output.is_none() {
        let mut root = Map::new();
        root.insert(key, value);
        *output = Some(Value::Object(root));
    } else {
        return Err(CatalogError::InvalidFormat);
    }
    Ok(())
}

/// Match the data shape of the existing XML catalogue port, including repeated
/// channel fields and CDATA. Text is decoded exactly once; descriptions are
/// converted to display prose later, independently of URL parsing.
pub fn xml(input: &str) -> Result<Value, CatalogError> {
    if input.len() > MAX_CATALOG_BYTES {
        return Err(CatalogError::LimitExceeded);
    }
    if input
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(CatalogError::InvalidFormat);
    }
    let mut rest = input.trim_start_matches('\u{feff}');
    let mut stack: Vec<Node> = Vec::new();
    let mut output = None;
    let mut count = 0;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->").ok_or(CatalogError::Truncated)?;
            rest = &after[end + 3..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("<?xml") {
            if !stack.is_empty() || output.is_some() {
                return Err(CatalogError::InvalidFormat);
            }
            let end = after.find("?>").ok_or(CatalogError::Truncated)?;
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").ok_or(CatalogError::Truncated)?;
            let node = stack.last_mut().ok_or(CatalogError::InvalidFormat)?;
            node.text.push_str(&after[..end]);
            if node.text.len() > MAX_METADATA_BYTES {
                return Err(CatalogError::LimitExceeded);
            }
            rest = &after[end + 3..];
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            return Err(CatalogError::InvalidFormat);
        }
        if rest.starts_with('<') {
            let end = tag_end(&rest[1..])? + 1;
            let tag = rest[1..end].trim();
            rest = &rest[end + 1..];
            if let Some(key) = tag.strip_prefix('/') {
                if !name(key) || stack.last().is_none_or(|node| node.name != key) {
                    return Err(CatalogError::InvalidFormat);
                }
                close(&mut stack, &mut output)?;
                continue;
            }
            if stack.is_empty() && output.is_some() {
                return Err(CatalogError::InvalidFormat);
            }
            let self_close = tag.ends_with('/');
            let tag = if self_close {
                tag[..tag.len() - 1].trim_end()
            } else {
                tag
            };
            let boundary = tag.find(char::is_whitespace).unwrap_or(tag.len());
            let key = &tag[..boundary];
            if !name(key) {
                return Err(CatalogError::InvalidFormat);
            }
            count += 1;
            if count > NODES || stack.len() >= DEPTH {
                return Err(CatalogError::LimitExceeded);
            }
            let mut fields = Map::new();
            for (key, value) in super::epg::attrs(&tag[boundary..])? {
                if !name(&key) {
                    return Err(CatalogError::InvalidFormat);
                }
                fields.insert(format!("@{key}"), Value::String(value));
            }
            stack.push(Node {
                name: key.into(),
                fields,
                text: String::new(),
            });
            if self_close {
                close(&mut stack, &mut output)?;
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let text = &rest[..end];
            if let Some(node) = stack.last_mut() {
                // The existing XML projection removes whitespace-only text
                // nodes, including indentation surrounding a CDATA URL.
                if !text.trim().is_empty() {
                    node.text.push_str(&super::epg::unescape(text)?);
                }
                if node.text.len() > MAX_METADATA_BYTES {
                    return Err(CatalogError::LimitExceeded);
                }
            } else if !text.trim().is_empty() {
                return Err(CatalogError::InvalidFormat);
            }
            rest = &rest[end..];
        }
    }
    if !stack.is_empty() {
        return Err(CatalogError::Truncated);
    }
    output.ok_or(CatalogError::InvalidFormat)
}

pub fn scalar(value: &Value) -> Option<&str> {
    value
        .as_str()
        .or_else(|| value.get("#text").and_then(Value::as_str))
        .or_else(|| value.get("#cdata").and_then(Value::as_str))
}

pub fn record_rows(catalog: &Value) -> Result<&[Value], CatalogError> {
    let rows = catalog["records"]
        .as_array()
        .ok_or(CatalogError::InvalidFormat)?;
    if rows.len() > MAX_CATALOG_ENTRIES {
        return Err(CatalogError::LimitExceeded);
    }
    Ok(rows)
}

pub fn prose(value: &str) -> Result<String, CatalogError> {
    super::vportal_text::plain_text(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_xml_catalogue_shape_keeps_folders_cdata_and_repeated_stream_variants() {
        let data=xml(r#"<?xml version="1.0"?><items><playlist_name>Films &amp; series</playlist_name><channel><title><![CDATA[Comedy]]></title><playlist_url><![CDATA[/comedy.xml?key=fixture&part=1]]></playlist_url></channel><channel><title>Episode 1</title><description><![CDATA[<b>Full story.</b><br/>Second sentence.]]></description><stream_url>https://media.invalid/one.mp4?x=1&amp;y=2</stream_url><stream_url>https://media.invalid/one-hd.mp4</stream_url></channel></items>"#).unwrap();
        assert_eq!(data["items"]["playlist_name"], "Films & series");
        let rows = data["items"]["channel"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["playlist_url"], "/comedy.xml?key=fixture&part=1");
        assert_eq!(
            rows[1]["stream_url"][0],
            "https://media.invalid/one.mp4?x=1&y=2"
        );
        assert_eq!(
            prose(rows[1]["description"].as_str().unwrap()).unwrap(),
            "Full story.\nSecond sentence."
        );
    }
    #[test]
    fn indentation_outside_cdata_does_not_become_part_of_media_addresses() {
        let data=xml("<items><channel><stream_url>\n  <![CDATA[https://media.invalid/a.mp4]]>\n</stream_url></channel></items>").unwrap();
        assert_eq!(
            data["items"]["channel"]["stream_url"],
            "https://media.invalid/a.mp4"
        );
    }
    #[test]
    fn entities_declarations_broken_nesting_and_depth_are_rejected_without_external_access() {
        for data in [
            "<!DOCTYPE items SYSTEM 'https://outside.invalid/source'><items/>",
            "<items>&external;</items>",
            "<items><channel></items>",
            "<items/ ><items/>",
        ] {
            assert!(xml(data).is_err(), "{data}");
        }
        assert!(xml(&("<a>".repeat(33) + &"</a>".repeat(33))).is_err());
    }
}

/// A provider may put its poster in the existing HTML description instead of
/// logo_30x30. Read only the explicit image src; execute no HTML or styles.
pub fn description_image(input: &str) -> Option<String> {
    if input.len() > MAX_METADATA_BYTES {
        return None;
    }
    let lower = input.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find("<img") {
        let start = at + found + 4;
        if lower
            .as_bytes()
            .get(start)
            .is_some_and(|b| !b.is_ascii_whitespace() && *b != b'>')
        {
            at = start;
            continue;
        }
        let length = tag_end(&input[start..]).ok()?;
        let mut attrs = &input[start..start + length];
        while !attrs.trim().is_empty() {
            attrs = attrs.trim_start();
            if attrs == "/" {
                break;
            }
            let end = attrs
                .find(|c: char| c.is_whitespace() || c == '=')
                .unwrap_or(attrs.len());
            if end == 0 {
                return None;
            }
            let key = &attrs[..end];
            attrs = attrs[end..].trim_start();
            let Some(value) = attrs.strip_prefix('=') else {
                continue;
            };
            let value = value.trim_start();
            let (content, remaining) =
                if let Some(quote) = value.chars().next().filter(|c| matches!(c, '\'' | '"')) {
                    let tail = &value[1..];
                    let end = tail.find(quote)?;
                    (&tail[..end], &tail[end + 1..])
                } else {
                    let end = value.find(char::is_whitespace).unwrap_or(value.len());
                    (&value[..end], &value[end..])
                };
            if key.eq_ignore_ascii_case("src") {
                return super::epg::unescape(content).ok();
            }
            attrs = remaining;
        }
        at = start + length + 1;
    }
    None
}

#[cfg(test)]
mod poster_tests {
    use super::*;
    #[test]
    fn description_poster_uses_only_actual_src_attribute() {
        assert_eq!(description_image(r#"<p>Story</p><IMG srcset="ignored.jpg 2x" alt="not src=https://wrong.invalid/a" src='/poster.jpg?x=1&amp;y=2'>"#).as_deref(),Some("/poster.jpg?x=1&y=2"));
    }
}
