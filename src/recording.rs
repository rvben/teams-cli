//! Meeting recordings announced in a chat. Teams posts one message per
//! recording. The desktop cache keeps its body, a `URIObject` listing the
//! recording and its transcript; Microsoft Graph replaces the body with an
//! `eventDetail` that carries the recording link only.

use serde_json::{Value, json};

use crate::error::AppError;

/// Rendered rows carry the visible text of a message, which holds neither form.
pub fn rendered_rows_unsupported() -> AppError {
    AppError::Unsupported(
        "messages recordings needs the recording links inside a message, which the rendered rows of a dedicated browser profile do not contain; use a Graph profile or a desktop profile that reads the Teams cache"
            .into(),
    )
}

/// Keep only recording messages and reduce each to the fields a caller needs to
/// fetch the recording or its transcript.
pub fn project(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .filter_map(|message| {
            let found = from_body(message).or_else(|| from_event_detail(message))?;
            Some(json!({
                "message_id": message["id"],
                "created": message["createdDateTime"],
                "title": found.title,
                "duration_seconds": found.duration_seconds,
                "recording_url": found.recording_url,
                "transcript_url": found.transcript_url,
                "transcript_id": found.transcript_id,
            }))
        })
        .collect()
}

#[derive(Default)]
struct Recording {
    title: Option<String>,
    duration_seconds: Option<u64>,
    recording_url: Option<String>,
    transcript_url: Option<String>,
    transcript_id: Option<String>,
}

fn from_body(message: &Value) -> Option<Recording> {
    let body = message["body"]["content"].as_str()?;
    if !body.contains("Video.2/CallRecording") {
        return None;
    }
    let link = |kind: &str| {
        let tag = tag_after(body, &format!("<item type=\"{kind}\""))?;
        let uri = attr(tag, "uri").filter(|uri| !uri.is_empty())?;
        Some((uri, attr(tag, "id").filter(|id| !id.is_empty())))
    };
    let video = link("onedriveForBusinessVideo");
    let transcript = link("onedriveForBusinessTranscript");
    // Teams also posts start and progress messages that carry no links yet.
    if video.is_none() && transcript.is_none() {
        return None;
    }
    let (transcript_url, transcript_id) = transcript.unzip();
    Some(Recording {
        title: between(body, "<Title>", "</Title>")
            .map(unescape)
            .filter(|title| !title.is_empty()),
        duration_seconds: tag_after(body, "<RecordingContent")
            .and_then(|tag| attr(tag, "duration"))
            .and_then(|text| clock_seconds(&text)),
        recording_url: video.map(|(uri, _)| uri),
        transcript_url,
        transcript_id: transcript_id.flatten(),
    })
}

fn from_event_detail(message: &Value) -> Option<Recording> {
    let detail = &message["eventDetail"];
    if !detail["@odata.type"]
        .as_str()?
        .ends_with(".callRecordingEventMessageDetail")
    {
        return None;
    }
    let text = |key: &str| detail[key].as_str().filter(|text| !text.is_empty());
    // A recording that is still being processed, or failed, has no link.
    let recording_url = text("callRecordingUrl")?.to_owned();
    Some(Recording {
        title: text("callRecordingDisplayName").map(String::from),
        duration_seconds: text("callRecordingDuration").and_then(iso_seconds),
        recording_url: Some(recording_url),
        ..Recording::default()
    })
}

/// The text of the tag that starts with `prefix`, up to its closing `>`.
fn tag_after<'a>(body: &'a str, prefix: &str) -> Option<&'a str> {
    let start = body.find(prefix)?;
    let rest = &body[start..];
    Some(&rest[..rest.find('>')?])
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')?;
    Some(unescape(&tag[start..start + end]))
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)?;
    Some(&text[start..start + end])
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Whole seconds of a `[d.]h:mm:ss[.fraction]` duration.
fn clock_seconds(text: &str) -> Option<u64> {
    let mut parts = text.split(':');
    let (head, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (days, hours) = match head.split_once('.') {
        Some((days, hours)) => (days.parse::<u64>().ok()?, hours),
        None => (0, head),
    };
    let whole = seconds.split_once('.').map_or(seconds, |(whole, _)| whole);
    let (hours, minutes, whole): (u64, u64, u64) = (
        hours.parse().ok()?,
        minutes.parse().ok()?,
        whole.parse().ok()?,
    );
    if minutes >= 60 || whole >= 60 {
        return None;
    }
    days.checked_mul(24)?
        .checked_add(hours)?
        .checked_mul(3600)?
        .checked_add(minutes * 60 + whole)
}

/// Whole seconds of an ISO 8601 duration of days, hours, minutes and seconds,
/// such as `PT1H2M3.5S`.
fn iso_seconds(text: &str) -> Option<u64> {
    let rest = text.strip_prefix('P')?;
    let (date, time) = rest.split_once('T').unwrap_or((rest, ""));
    if date.is_empty() && time.is_empty() {
        return None;
    }
    let mut total = 0u64;
    for (part, units) in [
        (date, &[('D', 86_400)][..]),
        (time, &[('H', 3_600), ('M', 60), ('S', 1)]),
    ] {
        let mut rest = part;
        for &(unit, seconds) in units {
            if let Some((number, tail)) = rest.split_once(unit) {
                let whole = match (unit, number.split_once('.')) {
                    ('S', Some((whole, _))) => whole,
                    _ => number,
                };
                total = whole
                    .parse::<u64>()
                    .ok()?
                    .checked_mul(seconds)
                    .and_then(|part| total.checked_add(part))?;
                rest = tail;
            }
        }
        if !rest.is_empty() {
            return None;
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"<URIObject type="Video.2/CallRecording.1" uri=""><Title>Review &amp; Plan</Title><a href="https://contoso-my.sharepoint.com/:v:/g/personal/alex/tok">Play</a><RecordingContent contentTypes="Recording+Transcript" timestamp="2026-12-04T10:02:28Z" duration="0:38:50.34"><item type="video" uri="" /><item type="amsTranscript" uri="https://ams.example/transcript" /><item type="onedriveForBusinessVideo" uri="https://contoso-my.sharepoint.com/:v:/g/personal/alex/tok" driveId="b!d" driveItemId="01A" /><item type="onedriveForBusinessTranscript" uri="https://contoso-my.sharepoint.com/personal/alex/_api/v2.1/drives/b!d/items/01A/versions/current/media/transcripts/t-1/content" id="t-1" driveId="b!d" driveItemId="01A" /></RecordingContent></URIObject>"#;

    fn message(id: &str, content: &str) -> Value {
        json!({"id": id, "createdDateTime": "2026-12-04T10:44:44Z", "body": {"content": content}})
    }

    fn event(detail: Value) -> Value {
        json!({
            "id": "9",
            "createdDateTime": "2026-12-04T10:44:44Z",
            "messageType": "systemEventMessage",
            "body": {"contentType": "html", "content": "<systemEventMessage/>"},
            "eventDetail": detail,
        })
    }

    #[test]
    fn extracts_links_and_metadata_from_a_cached_recording_message() {
        let rows = project(&[message("1", BODY)]);
        assert_eq!(
            rows,
            [json!({
                "message_id": "1",
                "created": "2026-12-04T10:44:44Z",
                "title": "Review & Plan",
                "duration_seconds": 2330,
                "recording_url": "https://contoso-my.sharepoint.com/:v:/g/personal/alex/tok",
                "transcript_url": "https://contoso-my.sharepoint.com/personal/alex/_api/v2.1/drives/b!d/items/01A/versions/current/media/transcripts/t-1/content",
                "transcript_id": "t-1",
            })]
        );
    }

    #[test]
    fn extracts_the_recording_link_from_a_graph_event() {
        let rows = project(&[event(json!({
            "@odata.type": "#microsoft.graph.callRecordingEventMessageDetail",
            "callRecordingStatus": "success",
            "callRecordingDisplayName": "Review & Plan",
            "callRecordingUrl": "https://contoso-my.sharepoint.com/:v:/g/personal/alex/tok",
            "callRecordingDuration": "PT38M50S",
        }))]);
        assert_eq!(
            rows,
            [json!({
                "message_id": "9",
                "created": "2026-12-04T10:44:44Z",
                "title": "Review & Plan",
                "duration_seconds": 2330,
                "recording_url": "https://contoso-my.sharepoint.com/:v:/g/personal/alex/tok",
                "transcript_url": null,
                "transcript_id": null,
            })]
        );
    }

    #[test]
    fn skips_graph_events_that_are_not_a_finished_recording() {
        let pending = event(json!({
            "@odata.type": "#microsoft.graph.callRecordingEventMessageDetail",
            "callRecordingStatus": "initial",
            "callRecordingUrl": null,
        }));
        let other = event(json!({
            "@odata.type": "#microsoft.graph.callEndedEventMessageDetail",
            "callRecordingUrl": "https://contoso-my.sharepoint.com/:v:/g/personal/alex/tok",
        }));
        assert!(project(&[pending, other]).is_empty());
    }

    #[test]
    fn skips_ordinary_messages() {
        assert!(project(&[message("1", "hello"), message("2", "<p>hi</p>")]).is_empty());
    }

    #[test]
    fn skips_recording_messages_without_any_link() {
        let body = r#"<URIObject type="Video.2/CallRecording.1"><RecordingContent duration="0:00:00"><item type="video" uri="" /><item type="onedriveForBusinessVideo" uri="" /><item type="onedriveForBusinessTranscript" uri="" id="t-1" /></RecordingContent></URIObject>"#;
        assert!(project(&[message("1", body)]).is_empty());
    }

    #[test]
    fn a_recording_without_a_transcript_has_null_transcript_fields() {
        for body in [
            BODY.replace("onedriveForBusinessTranscript", "other"),
            BODY.replace(
                r#"uri="https://contoso-my.sharepoint.com/personal/alex/_api/v2.1/drives/b!d/items/01A/versions/current/media/transcripts/t-1/content""#,
                r#"uri="""#,
            ),
        ] {
            let rows = project(&[message("1", &body)]);
            assert_eq!(rows.len(), 1, "{body}");
            assert!(rows[0]["recording_url"].is_string());
            assert!(rows[0]["transcript_url"].is_null(), "{body}");
            assert!(rows[0]["transcript_id"].is_null(), "{body}");
        }
    }

    #[test]
    fn durations_are_whole_seconds_and_unreadable_ones_are_absent() {
        assert_eq!(clock_seconds("0:38:50.34"), Some(2330));
        assert_eq!(clock_seconds("1.02:00:01"), Some(93_601));
        assert_eq!(clock_seconds("38:50"), None);
        assert_eq!(clock_seconds("0:61:00"), None);
        assert_eq!(iso_seconds("PT1H2M3.5S"), Some(3723));
        assert_eq!(iso_seconds("P1DT1S"), Some(86_401));
        assert_eq!(iso_seconds("PT0S"), Some(0));
        assert_eq!(iso_seconds("P"), None);
        assert_eq!(iso_seconds("PT5X"), None);
        assert_eq!(iso_seconds("P1M"), None);
        assert_eq!(clock_seconds("18446744073709551615:00:00"), None);
        assert_eq!(iso_seconds("PT18446744073709551615H"), None);
    }
}
