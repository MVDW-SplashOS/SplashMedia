//! YouTube's own words: what its pages and answers look like, and asking it
//! without an account (searching, channels, playlists). This is what the
//! scripts of youtube.com ask. For search, yt-dlp is there when it fails.

use crate::account::{AGENT, CHANGED, SITE};
use crate::playlists::{Entry, Place, Playlist};
use crate::web::Video;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

pub const OFFLINE: &str = "There is no internet connection.";
pub const SLOW: &str = "YouTube took too long to answer.";

/// Something in a list of YouTube.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Video(Video),
    /// picture and words: "1.2M subscribers"
    Channel(Who),
    Playlist(Playlist, String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Who {
    pub id: String,
    pub name: String,
    pub about: String,
    pub picture: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub items: Vec<Found>,
    /// where the next part is
    pub more: Option<Next>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Next {
    pub method: &'static str,
    pub token: String,
    /// of the account: what its page said about how to ask
    pub page: Option<std::sync::Arc<str>>,
}

/// What to look for; 0 is everything, the numbers are YouTube's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Filter {
    /// 2: newest, 3: most viewed
    pub sort: u8,
    /// 2: today, 3: this week, 4: this month, 5: this year
    pub date: u8,
    /// 1: videos, 2: channels, 3: playlists
    pub kind: u8,
    /// 1: under 4 minutes, 3: 4 to 20, 2: longer
    pub length: u8,
}

impl Filter {
    /// As YouTube has it in its addresses: a small protocol buffer.
    fn text(self) -> String {
        let mut inner = Vec::new();
        // only videos have these
        let videos = self.kind < 2;
        for (key, v) in [(0x08, if videos { self.date } else { 0 }), (0x10, self.kind), (0x18, if videos { self.length } else { 0 })] {
            if v > 0 {
                inner.extend([key, v]);
            }
        }
        let mut all = if self.sort > 0 && videos { vec![0x08, self.sort] } else { vec![] };
        if !inner.is_empty() {
            all.extend([0x12, inner.len() as u8]);
            all.extend(inner);
        }
        glib::base64_encode(&all).into()
    }
}

/// A page of a channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Videos,
    Shorts,
    Live,
    Playlists,
    Search,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Videos, Tab::Shorts, Tab::Live, Tab::Playlists];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Videos => "Videos",
            Tab::Shorts => "Shorts",
            Tab::Live => "Live",
            Tab::Playlists => "Playlists",
            Tab::Search => "Search",
        }
    }

    fn params(self) -> &'static str {
        match self {
            Tab::Videos => "EgZ2aWRlb3PyBgQKAjoA",
            Tab::Shorts => "EgZzaG9ydHPyBgUKA5oBAA==",
            Tab::Live => "EgdzdHJlYW1z8gYECgJ6AA==",
            Tab::Playlists => "EglwbGF5bGlzdHPyBgQKAkIA",
            Tab::Search => "EgZzZWFyY2jyBgQKAloA",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub who: Who,
    /// which it has
    pub tabs: Vec<Tab>,
    pub page: Page,
}

/// Asks YouTube; on a thread.
fn ask(method: &str, mut body: Value) -> Result<Value, String> {
    // (an old version keeps working for years)
    body["context"] = json!({ "client": { "clientName": "WEB", "clientVersion": "2.20260708.00.00", "hl": "en" } });
    let mut p = Command::new("curl")
        .args(["--silent", "--fail", "--compressed", "--proto", "=https", "--max-time", "25", "--max-filesize", "20000000", "--user-agent", AGENT, "--header", "Content-Type: application/json", "--data-binary", "@-", "--"])
        .arg(format!("{SITE}/youtubei/v1/{method}?prettyPrint=false")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| "YouTube needs curl, which is not installed.")?;
    if let Some(mut i) = p.stdin.take() {
        let _ = i.write_all(body.to_string().as_bytes());
    }
    let o = p.wait_with_output().map_err(|e| e.to_string())?;
    match o.status.code() {
        Some(0) => serde_json::from_slice(&o.stdout).map_err(|_| CHANGED.into()),
        Some(5..=7) => Err(OFFLINE.into()),
        Some(28) => Err(SLOW.into()),
        _ => Err("YouTube did not answer.".into()),
    }
}

pub fn search(words: &str, filter: Filter) -> Result<Page, String> {
    let mut body = json!({ "query": words });
    let f = filter.text();
    if !f.is_empty() {
        body["params"] = f.into();
    }
    Ok(page(&ask("search", body)?, "search"))
}

pub fn more(next: &Next) -> Result<Page, String> {
    if let Some(p) = &next.page {
        return crate::account::more(p, next);
    }
    Ok(page(&ask(next.method, json!({ "continuation": next.token }))?, next.method))
}

pub fn channel(id: &str, tab: Tab, words: &str) -> Result<Channel, String> {
    let mut body = json!({ "browseId": known(id)?, "params": tab.params() });
    if tab == Tab::Search {
        body["query"] = words.into();
    }
    Ok(a_channel(id, tab, &ask("browse", body)?))
}

/// A playlist that everybody may see.
pub fn playlist(id: &str) -> Result<Playlist, String> {
    let data = ask("browse", json!({ "browseId": format!("VL{}", known(id)?) }))?;
    let mut p = contents(id, &data);
    let mut more = continuation(&data["contents"]);
    for _ in 0..49 {
        let Some(token) = more.take() else { break };
        let answer = ask("browse", json!({ "continuation": token }))?;
        let before = p.entries.len();
        entries(&answer, &mut p.entries);
        more = continuation(&answer).filter(|_| p.entries.len() > before);
    }
    p.count = p.entries.len();
    p.editable = false;
    if p.title.is_empty() && p.entries.is_empty() {
        return Err("It is private, or gone.".into());
    }
    Ok(p)
}

fn a_channel(id: &str, tab: Tab, data: &Value) -> Channel {
    let mut tabs = Vec::new();
    let mut here = tab == Tab::Search;
    find(&data["contents"], "tabRenderer", &mut |t| {
        if let Some(k) = Tab::ALL.into_iter().find(|k| t["title"] == k.title()) {
            tabs.push(k);
            here |= k == tab && t["selected"] == true;
        }
    });
    let header = &data["header"];
    let mut about = Vec::new();
    find(&first(header, "metadataRows").unwrap_or_default(), "content", &mut |t| about.extend(t.as_str().map(String::from)));
    let who = Who {
        id: id.into(),
        name: data["metadata"]["channelMetadataRenderer"]["title"].as_str().unwrap_or("").into(),
        about: about.join(" · "),
        picture: first(header, "image").and_then(|i| first(&i, "sources")).map(|s| picture(&s)).unwrap_or_default(),
    };
    // without that page YouTube shows another one
    Channel { who, tabs, page: if here { page(data, "browse") } else { Page::default() } }
}

pub fn page(data: &Value, method: &'static str) -> Page {
    let mut p = Page::default();
    for (k, v) in data.as_object().into_iter().flatten().filter(|(k, _)| *k == "contents" || k.starts_with("onResponseReceived")) {
        let _ = k;
        items(v, &mut p.items);
        for name in ["continuationItemRenderer", "continuationItemViewModel"] {
            find(v, name, &mut |c| {
                if let Some(t) = first(c, "token").and_then(|t| t.as_str().map(String::from)) {
                    p.more = Some(Next { method, token: t, page: None });
                }
            });
        }
    }
    p
}

fn items(v: &Value, all: &mut Vec<Found>) {
    let Value::Object(o) = v else {
        return v.as_array().into_iter().flatten().for_each(|v| items(v, all));
    };
    for (k, v) in o {
        let found = match k.as_str() {
            "adSlotRenderer" | "reelShelfRenderer" | "gridShelfViewModel" => None,
            "videoRenderer" | "gridVideoRenderer" => renderer(v).map(Found::Video),
            "shortsLockupViewModel" => short(v).map(Found::Video),
            "lockupViewModel" if v["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST" || v["contentType"] == "LOCKUP_CONTENT_TYPE_PODCAST" => a_playlist(v),
            "lockupViewModel" => lockup(v).map(Found::Video),
            "playlistRenderer" | "gridPlaylistRenderer" => old_playlist(v),
            "channelRenderer" => v["channelId"].as_str().filter(|i| known(i).is_ok()).map(|id| Found::Channel(Who {
                id: id.into(),
                name: words(&v["title"]),
                // YouTube has the number of subscribers under this name
                about: [&v["videoCountText"], &v["subscriberCountText"]].into_iter().map(words).find(|t| t.contains("subscriber")).unwrap_or_default(),
                picture: picture(&v["thumbnail"]["thumbnails"]),
            })),
            _ => {
                items(v, all);
                None
            }
        };
        if let Some(f) = found.filter(|f| !all.contains(f)) {
            all.push(f);
        }
    }
}

fn number(t: &str) -> Option<usize> {
    t.split_whitespace().next()?.replace(['.', ','], "").parse().ok()
}

fn listed(id: &Value, title: String, count: usize, picture: String, by: String) -> Option<Found> {
    let id = id.as_str().filter(|i| known(i).is_ok())?;
    Some(Found::Playlist(Playlist { place: Place::YouTube(id.into()), title, entries: vec![], count, picture, editable: false }, by))
}

fn a_playlist(v: &Value) -> Option<Found> {
    let about = &v["metadata"]["lockupMetadataViewModel"];
    let mut count = None;
    texts(&v["contentImage"], &mut |t| count = count.or(number(t)));
    let by = &about["metadata"]["contentMetadataViewModel"]["metadataRows"][0]["metadataParts"][0]["text"]["content"];
    let by = by.as_str().filter(|b| *b != "Playlist").unwrap_or("");
    listed(&v["contentId"], about["title"]["content"].as_str()?.into(), count.unwrap_or(0), first(&v["contentImage"], "sources").map(|s| picture(&s)).unwrap_or_default(), by.into())
}

fn old_playlist(v: &Value) -> Option<Found> {
    let count = number(v["videoCount"].as_str().unwrap_or("")).or_else(|| number(&words(&v["videoCountShortText"]))).unwrap_or(0);
    listed(&v["playlistId"], words(&v["title"]), count, first(v, "thumbnails").map(|t| if t[0]["thumbnails"].is_array() { picture(&t[0]["thumbnails"]) } else { picture(&t) }).unwrap_or_default(), words(&v["shortBylineText"]))
}

fn short(v: &Value) -> Option<Video> {
    let text = &v["overlayMetadata"];
    Some(Video { url: address(&first(&v["onTap"], "videoId")?)?, title: text["primaryText"]["content"].as_str()?.into(), about: text["secondaryText"]["content"].as_str().map(String::from).or_else(|| first(&text["secondRow"], "content").and_then(|c| c.as_str().map(String::from))).unwrap_or_default(), picture: first(&v["thumbnailViewModel"], "sources").map(|s| picture(&s)).unwrap_or_default(), ..Default::default() })
}

/// An id goes into an address: nothing else may.
pub fn known(id: &str) -> Result<&str, String> {
    let ok = (2..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    if ok { Ok(id) } else { Err("That is no playlist of YouTube.".into()) }
}

/// Calls `f` with everything called `name`.
pub fn find(v: &Value, name: &str, f: &mut impl FnMut(&Value)) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| find(v, name, f)),
        Value::Object(o) => o.iter().for_each(|(k, v)| if k == name { f(v) } else { find(v, name, f) }),
        _ => {}
    }
}

pub fn first(v: &Value, name: &str) -> Option<Value> {
    let mut r = None;
    find(v, name, &mut |v| {
        r.get_or_insert_with(|| v.clone());
    });
    r
}

/// Where the rest of the list is.
pub fn continuation(v: &Value) -> Option<String> {
    let mut last = None;
    for name in ["continuationItemRenderer", "continuationItemViewModel"] {
        // the page has others too: of the comments, of what it recommends
        let within = first(v, "playlistVideoListRenderer").or_else(|| first(v, "continuationItems")).or_else(|| first(v, "itemSectionRenderer")).unwrap_or_default();
        find(&within, name, &mut |c| last = first(c, "token").and_then(|t| t.as_str().map(String::from)).or(last.take()));
    }
    last
}

pub fn contents(id: &str, data: &Value) -> Playlist {
    let mut all = Vec::new();
    entries(&data["contents"], &mut all);
    let title = first(&data["metadata"], "playlistMetadataRenderer").and_then(|m| m["title"].as_str().map(String::from)).or_else(|| first(&data["header"], "pageTitle").and_then(|t| t.as_str().map(String::from))).unwrap_or_default();
    // an empty one of the user has the button that deletes it
    let editable = id != "LL" && (all.iter().any(|e| !e.set_id.is_empty()) || ["isEditable", "editableDetails"].iter().any(|k| first(data, k).is_some_and(|v| v != false)) || first(data, "deletePlaylistEndpoint").or_else(|| first(data, "deletePlaylistServiceEndpoint")).is_some());
    Playlist { place: Place::YouTube(id.into()), title, count: all.len(), picture: all.first().map(Entry::art).unwrap_or_default(), entries: all, editable }
}

/// The videos of a playlist's page, in order. The same one can be in it twice.
pub fn entries(v: &Value, all: &mut Vec<Entry>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| entries(v, all)),
        Value::Object(o) => {
            for (k, v) in o {
                let video = match k.as_str() {
                    "lockupViewModel" => lockup(v),
                    // what YouTube recommends below it
                    "playlistVideoRenderer" if v["style"] == "PLAYLIST_VIDEO_RENDERER_STYLE_RECOMMENDED_VIDEO" => None,
                    "playlistVideoRenderer" => renderer(v),
                    _ => {
                        entries(v, all);
                        continue;
                    }
                };
                if let Some(e) = video {
                    let set_id = first(v, "setVideoId").and_then(|s| s.as_str().map(String::from)).unwrap_or_default();
                    all.push(Entry { set_id, ..Entry::from(&e) });
                }
            }
        }
        _ => {}
    }
}

impl From<&Video> for Entry {
    fn from(v: &Video) -> Entry {
        Entry { uri: v.url.clone(), title: v.title.clone(), artist: v.channel.clone(), length: v.duration, picture: v.picture.clone(), ..Default::default() }
    }
}

pub fn videos(data: &Value) -> Vec<Video> {
    let mut found = Vec::new();
    collect(&data["contents"], &mut found);
    found
}

pub fn collect(v: &Value, found: &mut Vec<Video>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| collect(v, found)),
        Value::Object(o) => {
            for (k, v) in o {
                let video = match k.as_str() {
                    "adSlotRenderer" => continue,
                    "lockupViewModel" => lockup(v),
                    "videoRenderer" | "gridVideoRenderer" => renderer(v),
                    _ => {
                        collect(v, found);
                        continue;
                    }
                };
                if let Some(video) = video.filter(|v| found.iter().all(|f| f.url != v.url)) {
                    found.push(video);
                }
            }
        }
        _ => {}
    }
}

/// The address of a video, if `id` is one.
pub fn address(id: &Value) -> Option<String> {
    let id = id.as_str()?;
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| format!("https://www.youtube.com/watch?v={id}"))
}

/// A picture large enough for a card, or the largest.
pub fn picture(all: &Value) -> String {
    let all: Vec<&Value> = all.as_array().into_iter().flatten().collect();
    let width = |p: &&&Value| p["width"].as_i64().unwrap_or(0);
    let p = all.iter().filter(|p| width(p) >= 320).min_by_key(width).or(all.iter().max_by_key(width));
    let url = p.and_then(|p| p["url"].as_str()).unwrap_or("");
    if url.starts_with("//") { format!("https:{url}") } else { url.into() }
}

/// "1:02:03" in seconds; 0 for "LIVE".
pub fn seconds(s: &str) -> f64 {
    s.trim().split(':').try_fold(0u32, |t, p| p.parse::<u32>().ok().and_then(|p| t.checked_mul(60)?.checked_add(p))).unwrap_or(0).into()
}

fn is_number_or_date(t: &str) -> bool {
    let counted = t.starts_with(|c: char| c.is_ascii_digit()) || t.starts_with("No ");
    (counted && [" views", " view", " watching", " ago"].iter().any(|e| t.ends_with(e))) || ["Streamed ", "Premiere", "Scheduled "].iter().any(|s| t.starts_with(s))
}

fn channel_id(v: &Value) -> String {
    let mut id = String::new();
    find(v, "browseId", &mut |b| {
        if let Some(b) = b.as_str().filter(|b| id.is_empty() && b.starts_with("UC") && known(b).is_ok()) {
            id = b.into();
        }
    });
    id
}

pub fn lockup(v: &Value) -> Option<Video> {
    if v["contentType"].as_str().is_some_and(|t| t != "LOCKUP_CONTENT_TYPE_VIDEO") {
        return None;
    }
    let thumbnail = &v["contentImage"]["thumbnailViewModel"];
    let about = &v["metadata"]["lockupMetadataViewModel"];
    // who made it, how often it was seen, when: not always all of them
    let (mut channel, mut rest) = (String::new(), Vec::new());
    for part in about["metadata"]["contentMetadataViewModel"]["metadataRows"].as_array().into_iter().flatten().flat_map(|r| r["metadataParts"].as_array().into_iter().flatten()) {
        let t = part["text"]["content"].as_str().unwrap_or("");
        if is_number_or_date(t) {
            rest.push(t.to_string());
        } else if channel.is_empty() {
            channel = t.into();
        }
    }
    let mut length = 0.0;
    texts(&thumbnail["overlays"], &mut |t| length = f64::max(length, seconds(t)));
    Some(Video { url: address(&v["contentId"])?, title: about["title"]["content"].as_str()?.into(), channel, channel_id: channel_id(about), avatar: first(&about["image"], "sources").map(|s| picture(&s)).unwrap_or_default(), about: rest.join(" · "), duration: length, picture: picture(&thumbnail["image"]["sources"]) })
}

/// Every "text" in it.
pub fn texts(v: &Value, f: &mut impl FnMut(&str)) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| texts(v, f)),
        Value::Object(o) => o.iter().for_each(|(k, v)| match v.as_str() {
            Some(s) if k == "text" => f(s),
            _ => texts(v, f),
        }),
        _ => {}
    }
}

pub fn words(v: &Value) -> String {
    match v["simpleText"].as_str() {
        Some(s) => s.to_string(),
        None => v["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect(),
    }
}

/// The older shape of a card.
pub fn renderer(v: &Value) -> Option<Video> {
    let text = words;
    let channel = ["ownerText", "shortBylineText", "longBylineText"].iter().map(|k| text(&v[k])).find(|t| !t.is_empty()).unwrap_or_default();
    Some(Video { url: address(&v["videoId"])?, title: text(&v["title"]), channel, channel_id: channel_id(&json!([v["ownerText"], v["shortBylineText"], v["longBylineText"]])), avatar: first(&v["channelThumbnailSupportedRenderers"], "thumbnails").map(|t| picture(&t)).unwrap_or_default(), about: [text(&v["shortViewCountText"]), text(&v["publishedTimeText"])].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "), duration: seconds(&text(&v["lengthText"])), picture: picture(&v["thumbnail"]["thumbnails"]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters() {
        assert_eq!(Filter::default().text(), "");
        assert_eq!(Filter { kind: 2, ..Default::default() }.text(), "EgIQAg==");
        assert_eq!(Filter { sort: 3, date: 3, kind: 1, length: 2 }.text(), "CAMSBggDEAEYAg==");
        assert_eq!(Filter { sort: 3, date: 3, kind: 2, length: 2 }.text(), "EgIQAg==");
    }

    #[test]
    fn a_search() {
        let v = json!({"estimatedResults": "1", "contents": {"twoColumnSearchResultsRenderer": {"primaryContents": {"sectionListRenderer": {"contents": [
            {"itemSectionRenderer": {"contents": [
                {"channelRenderer": {"channelId": "UCabc", "title": {"simpleText": "Chan"}, "videoCountText": {"simpleText": "1.2M subscribers"}, "subscriberCountText": {"simpleText": "@chan"}, "thumbnail": {"thumbnails": [{"url": "//yt3/a", "width": 176}]}}},
                {"videoRenderer": {"videoId": "abcdefghi_1", "title": {"runs": [{"text": "V"}]}, "ownerText": {"runs": [{"text": "Chan", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCabc"}}}]}, "lengthText": {"simpleText": "1:01"}, "shortViewCountText": {"simpleText": "2.5M views"}, "publishedTimeText": {"simpleText": "1 year ago"}, "channelThumbnailSupportedRenderers": {"channelThumbnailWithLinkRenderer": {"thumbnail": {"thumbnails": [{"url": "https://yt3/v", "width": 68}]}}}}},
                {"lockupViewModel": {"contentId": "PL1", "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentImage": {"x": {"sources": [{"url": "https://i/p"}], "text": "11 lessons"}}, "metadata": {"lockupMetadataViewModel": {"title": {"content": "L"}, "metadata": {"contentMetadataViewModel": {"metadataRows": [{"metadataParts": [{"text": {"content": "Chan"}}]}]}}}}}}]}},
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "T"}}}}]}}}},
            "header": {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "NO"}}}}});
        let p = page(&v, "search");
        assert_eq!(p.more, Some(Next { method: "search", token: "T".into(), page: None }));
        let [Found::Channel(c), Found::Video(v), Found::Playlist(l, by)] = p.items.as_slice() else { panic!("{:?}", p.items) };
        assert_eq!((c.about.as_str(), c.picture.as_str()), ("1.2M subscribers", "https://yt3/a"));
        assert_eq!((v.about.as_str(), v.channel_id.as_str(), v.avatar.as_str(), v.duration), ("2.5M views · 1 year ago", "UCabc", "https://yt3/v", 61.0));
        assert_eq!((l.count, by.as_str()), (11, "Chan"));
    }

    #[test]
    fn a_channel_page() {
        let v = json!({"metadata": {"channelMetadataRenderer": {"title": "Chan"}}, "header": {"x": {"image": {"a": {"sources": [{"url": "https://yt3/a", "width": 160}]}}, "metadataRows": [{"metadataParts": [{"text": {"content": "@chan"}}]}, {"metadataParts": [{"text": {"content": "3 subscribers"}}]}]}},
            "contents": {"tabs": [{"tabRenderer": {"title": "Home"}}, {"tabRenderer": {"title": "Videos", "selected": true, "content": {"lockupViewModel": {"contentId": "abcdefghi_1", "metadata": {"lockupMetadataViewModel": {"title": {"content": "V"}, "metadata": {"contentMetadataViewModel": {"metadataRows": [{"metadataParts": [{"text": {"content": "370K views"}}, {"text": {"content": "1 month ago"}}]}]}}}}}}}}]}});
        let c = a_channel("UCabc", Tab::Videos, &v);
        assert_eq!((c.who.about.as_str(), c.tabs.as_slice(), c.page.items.len()), ("@chan · 3 subscribers", &[Tab::Videos][..], 1));
        let Found::Video(video) = &c.page.items[0] else { panic!() };
        assert_eq!((video.channel.as_str(), video.about.as_str()), ("", "370K views · 1 month ago"));
        assert!(a_channel("UCabc", Tab::Live, &v).page.items.is_empty());
    }

    #[test]
    fn older_shapes() {
        let v = json!({"contents": [
            {"adSlotRenderer": {"videoRenderer": {"videoId": "abcdefghi_0", "title": {"simpleText": "Ad"}}}},
            {"shortsLockupViewModel": {"onTap": {"x": {"videoId": "abcdefghi_1"}}, "overlayMetadata": {"primaryText": {"content": "Short"}, "secondaryText": {"content": "1M views"}}, "thumbnailViewModel": {"x": {"sources": [{"url": "https://i/s"}]}}}},
            {"shortsLockupViewModel": {"onTap": {"x": {"videoId": "abcdefghi_2"}}, "overlayMetadata": {"primaryText": {"content": "Other"}, "secondRow": {"x": {"content": "2M views"}}}}},
            {"playlistRenderer": {"playlistId": "PL1", "title": {"simpleText": "Old"}, "videoCount": "1,234", "shortBylineText": {"simpleText": "Chan"}, "thumbnails": [{"thumbnails": [{"url": "https://i/p"}]}]}},
            {"gridPlaylistRenderer": {"playlistId": "PL2", "title": {"simpleText": "Grid"}, "videoCountShortText": {"simpleText": "7"}, "thumbnail": {"thumbnails": [{"url": "https://i/g"}]}}}]});
        let p = page(&v, "browse");
        let [Found::Video(a), Found::Video(b), Found::Playlist(c, by), Found::Playlist(d, _)] = p.items.as_slice() else { panic!("{:?}", p.items) };
        assert_eq!((a.title.as_str(), a.about.as_str(), a.picture.as_str(), b.about.as_str()), ("Short", "1M views", "https://i/s", "2M views"));
        assert_eq!((c.count, c.picture.as_str(), by.as_str()), (1234, "https://i/p", "Chan"));
        assert_eq!((d.count, d.picture.as_str()), (7, "https://i/g"));
    }

    #[test]
    fn tabs() {
        assert_eq!(Tab::ALL.map(Tab::title), ["Videos", "Shorts", "Live", "Playlists"]);
        assert_eq!(Tab::Search.title(), "Search");
        let all: std::collections::HashSet<_> = Tab::ALL.into_iter().map(Tab::params).collect();
        assert_eq!(all.len(), 4);
    }
}
