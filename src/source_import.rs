use crate::catalog::{Source, http_url};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Form {
    name: String,
    playlist: String,
    guide: String,
    server: String,
    username: String,
    password: String,
    convert: bool,
}

pub(crate) struct Import {
    pub name: String,
    pub source: Source,
    pub origin: String,
}

fn address(raw: &str) -> Option<url::Url> {
    let url = http_url(raw)?;
    (url.username().is_empty() && url.password().is_none() && !raw.chars().any(char::is_control))
        .then_some(url)
}

pub(crate) fn parse(bytes: &[u8]) -> Option<Import> {
    let fields = serde_json::from_slice::<Form>(bytes).ok()?;
    if fields.name.chars().count() > 64 || fields.name.chars().any(char::is_control) {
        return None;
    }
    let guide_origin = if fields.guide.is_empty() {
        None
    } else {
        Some(address(&fields.guide)?.origin().ascii_serialization())
    };
    let mut source = Source {
        guide: fields.guide,
        ..Source::default()
    };
    let mut origin = if fields.playlist.is_empty() {
        if fields.convert || fields.username.trim().is_empty() || fields.password.trim().is_empty()
        {
            return None;
        }
        let url = address(&fields.server)?;
        if url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        source.server = fields.server;
        source.username = fields.username;
        source.password = fields.password;
        url.origin().ascii_serialization()
    } else {
        if !fields.server.is_empty() || !fields.username.is_empty() || !fields.password.is_empty() {
            return None;
        }
        let mut url = address(&fields.playlist)?;
        if fields.convert {
            if !url.path().ends_with("/get.php") {
                return None;
            }
            let parameter = |key| {
                let mut values = url.query_pairs().filter(|(k, _)| k == key);
                let value = values.next()?.1.into_owned();
                (values.next().is_none() && !value.trim().is_empty()).then_some(value)
            };
            source.username = parameter("username")?;
            source.password = parameter("password")?;
            url.path_segments_mut().ok()?.pop();
            url.set_query(None);
            url.set_fragment(None);
            source.server = url.as_str().trim_end_matches('/').to_owned();
        } else {
            source.playlist = fields.playlist;
        }
        url.origin().ascii_serialization()
    };
    if let Some(guide) = guide_origin.filter(|guide| guide != &origin) {
        origin.push_str("\nXMLTV · ");
        origin.push_str(&guide);
    }
    Some(Import {
        name: fields.name.trim().to_owned(),
        source,
        origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_playlist_unless_requested_and_never_displays_account_parameters() {
        let link = "https://host:5000/path/get.php?username=a%20b&password=c%2Bd&type=m3u_plus";
        let mut form = json!({"playlist":link,"name":" Group A ", "guide":"https://guide/a"});
        let original = parse(form.to_string().as_bytes()).unwrap();
        assert_eq!(original.origin, "https://host:5000\nXMLTV · https://guide");
        assert_eq!(original.name, "Group A");
        assert_eq!(original.source.playlist, link);
        assert!(original.source.server.is_empty());
        form["convert"] = true.into();
        let converted = parse(form.to_string().as_bytes()).unwrap();
        assert_eq!(converted.source.server, "https://host:5000/path");
        assert!(converted.source.playlist.is_empty());
        assert_eq!(converted.source.username, "a b");
        assert_eq!(converted.source.password, "c+d");
        assert_eq!(converted.source.guide, "https://guide/a");
        assert_eq!(
            converted.source.api("a", None).unwrap().path(),
            "/path/player_api.php"
        );
    }

    #[test]
    fn accepts_account_and_rejects_mixed_incomplete_or_unexpected_fields() {
        let account = json!({"server":"http://host","username":"u","password":"p"});
        assert_eq!(
            parse(account.to_string().as_bytes())
                .unwrap()
                .source
                .username,
            "u"
        );
        for bad in [
            json!({"server":"http://host","username":"u"}),
            json!({"server":"http://host/?q","username":"u","password":"p"}),
            json!({"server":"http://host/#path","username":"u","password":"p"}),
            json!({"server":"http://host","playlist":"https://host/a"}),
            json!({"playlist":"file:///a"}),
            json!({"playlist":"https://host/a","guide":"data:a"}),
            json!({"playlist":"https://host/a","playback_webhook":"https://host/b"}),
            json!({"playlist":"https://host/a?username=u&password=p","convert":true}),
            json!({"playlist":"https://host/get.php?username=u&username=v&password=p","convert":true}),
            json!({"playlist":"http://u:p@host/a"}),
        ] {
            assert!(parse(bad.to_string().as_bytes()).is_none());
        }
    }
}
