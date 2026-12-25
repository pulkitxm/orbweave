pub fn origin_of(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.split([':']).next().map(|scheme| format!("{scheme}:")).unwrap_or_default();
    };
    let rest = &url[scheme_end + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{}://{}", url[..scheme_end].to_ascii_lowercase(), host.to_ascii_lowercase())
}

pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[1..4] != b"PNG" || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((width, height))
}

pub fn file_name_of(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    (!name.is_empty()).then(|| name.to_string())
}

pub fn url_file_name(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let after_scheme = path.find("://").map(|index| &path[index + 3..]).unwrap_or(path);
    let (_, path) = after_scheme.split_once('/')?;
    file_name_of(path)
}

pub fn major_version(version: &str) -> Option<u32> {
    version.trim().split(['.', ' ']).next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_keep_scheme_host_and_port() {
        assert_eq!(origin_of("https://Example.com/a/b?c#d"), "https://example.com");
        assert_eq!(origin_of("http://127.0.0.1:8080/x"), "http://127.0.0.1:8080");
        assert_eq!(origin_of("https://user:pw@site.test/"), "https://site.test");
        assert_eq!(origin_of("data:text/html,hi"), "data:");
    }

    #[test]
    fn png_headers_give_dimensions() {
        let mut png = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&800u32.to_be_bytes());
        png.extend_from_slice(&600u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((800, 600)));
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn file_names_come_from_paths_and_urls() {
        assert_eq!(file_name_of("C:\\Users\\a\\Downloads\\report.txt").as_deref(), Some("report.txt"));
        assert_eq!(file_name_of("/tmp/x.pdf").as_deref(), Some("x.pdf"));
        assert_eq!(file_name_of("dir/"), None);
        assert_eq!(url_file_name("http://127.0.0.1:9/files/report.txt?x=1").as_deref(), Some("report.txt"));
        assert_eq!(url_file_name("https://site.test/"), None);
        assert_eq!(url_file_name("https://site.test"), None);
    }

    #[test]
    fn major_versions_come_from_the_first_field() {
        assert_eq!(major_version("131.0.2903.70"), Some(131));
        assert_eq!(major_version(" 120.0.2210.55 canary"), Some(120));
        assert_eq!(major_version("99"), Some(99));
        assert_eq!(major_version("beta"), None);
        assert_eq!(major_version(""), None);
    }
}
