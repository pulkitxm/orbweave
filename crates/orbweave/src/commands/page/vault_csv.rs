use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use orbweave_core::{PageSettings, VaultEntry, origin_host};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{flag, text};
use super::vault::vault_spec;
use super::vault_queue;
use super::vault_store::{Login, Saved, existing_login, person_only, save_login, site_origin, stored_secret};
use crate::command::Command;
use crate::commands::browse::navigation::expand_home;
use crate::error::{CommandError, ErrorCode};

const MAX_MEGABYTES: u64 = 10;
const MAX_BYTES: u64 = MAX_MEGABYTES * 1024 * 1024;
const MAX_HELD: usize = 64 << 20;
const MANY_ADDRESSES: &str = "login_uri";
const ADDRESS_HEADERS: &[&str] = &["url", MANY_ADDRESSES];
const USERNAME_HEADERS: &[&str] = &["username", "login_username"];
const PASSWORD_HEADERS: &[&str] = &["password", "login_password"];
const TOTP_HEADERS: &[&str] = &["otpauth", "login_totp"];
const EXPORT_HEADER: &str = "url,username,password,otpauth\r\n";

pub fn commands() -> Vec<Command> {
    vec![import(), export()]
}

fn path_field(what: &'static str) -> Field {
    Field::required("path", what, Shape::formatted("path"))
}

fn problem(message: impl Into<String>) -> CommandError {
    CommandError::new(ErrorCode::NotActionable, message)
}

fn given_path(args: &Value) -> Result<PathBuf, CommandError> {
    let path = expand_home(text(args, "path").unwrap_or_default());
    if path.is_absolute() { Ok(path) } else { Err(problem("the path must be absolute or start with ~/")) }
}

struct Record {
    line: usize,
    fields: Vec<String>,
}

fn read_records(text: &str) -> Result<Vec<Record>, CommandError> {
    let mut chars = text.strip_prefix('\u{feff}').unwrap_or(text).chars().peekable();
    let mut records = Vec::new();
    let mut line = 1;
    while chars.peek().is_some() {
        let mut record = Record { line, fields: Vec::new() };
        loop {
            let mut field = String::new();
            let quoted = chars.next_if_eq(&'"').is_some();
            if quoted {
                loop {
                    match chars.next() {
                        Some('"') if chars.next_if_eq(&'"').is_some() => field.push('"'),
                        Some('"') => break,
                        Some(c) => {
                            line += usize::from(c == '\n');
                            field.push(c);
                        }
                        None => return Err(problem(format!("the row at line {} has a quoted field that never ends", record.line))),
                    }
                }
                chars.next_if_eq(&'\r');
            } else {
                while let Some(c) = chars.next_if(|c| !matches!(c, ',' | '\n')) {
                    field.push(c);
                }
            }
            let end = chars.next();
            if quoted && !matches!(end, None | Some(',' | '\n')) {
                return Err(problem(format!("line {line} has text after a quoted field")));
            }
            if !quoted && end == Some('\n') && field.ends_with('\r') {
                field.pop();
            }
            record.fields.push(field);
            if end != Some(',') {
                line += 1;
                break;
            }
        }
        if record.fields != [""] {
            records.push(record);
        }
    }
    Ok(records)
}

fn write_field(out: &mut String, value: &str) {
    let plain = !value.contains(['"', ',', '\r', '\n']) && value.trim() == value;
    if plain {
        out.push_str(value);
    } else {
        out.push('"');
        out.push_str(&value.replace('"', "\"\""));
        out.push('"');
    }
}

fn starts_an_address(piece: &str) -> bool {
    let piece = piece.trim();
    if let Some((scheme, _)) = piece.split_once("://")
        && !scheme.contains(['/', '?', '#', '='])
    {
        return true;
    }
    let host = origin_host(piece);
    let named = |(name, top): (&str, &str)| !name.is_empty() && top.len() > 1 && top.starts_with(|c: char| c.is_alphabetic());
    host == "localhost" || host.parse::<IpAddr>().is_ok() || host.rsplit_once('.').is_some_and(named)
}

fn split_addresses(field: &str) -> Vec<String> {
    let mut addresses: Vec<String> = Vec::new();
    for piece in field.split([',', '\n']) {
        match addresses.last_mut() {
            Some(last) if !starts_an_address(piece) => {
                last.push(',');
                last.push_str(piece);
            }
            _ => addresses.push(piece.to_owned()),
        }
    }
    addresses
}

struct Parsed {
    logins: Vec<Login>,
    skipped: u64,
}

fn parse_logins(text: &str) -> Result<Parsed, CommandError> {
    let mut records = read_records(text)?.into_iter();
    let header: Vec<String> =
        records.next().ok_or_else(|| problem("the file is empty"))?.fields.iter().map(|name| name.trim().to_ascii_lowercase()).collect();
    let column = |names: &[&str]| header.iter().position(|name| names.contains(&name.as_str()));
    let (Some(address), Some(password)) = (column(ADDRESS_HEADERS), column(PASSWORD_HEADERS)) else {
        return Err(problem("the first line must name a web address column (url or login_uri) and a password column"));
    };
    let (username, totp) = (column(USERNAME_HEADERS), column(TOTP_HEADERS));
    let mut parsed = Parsed { logins: Vec::new(), skipped: 0 };
    let mut held = 0;
    let mut places: BTreeMap<(String, String), usize> = BTreeMap::new();
    for Record { line, fields } in records {
        if fields.iter().skip(header.len()).any(|extra| !extra.is_empty()) {
            return Err(problem(format!("the row at line {line} has more fields than the first line")));
        }
        let value = |at: Option<usize>| at.and_then(|at| fields.get(at)).cloned().unwrap_or_default();
        let field = value(Some(address));
        let addresses = if header[address] == MANY_ADDRESSES { split_addresses(&field) } else { vec![field] };
        let origins: Vec<String> = addresses.iter().filter_map(|address| site_origin(address)).collect();
        let secret = value(Some(password));
        if origins.is_empty() || secret.is_empty() {
            parsed.skipped += 1;
            continue;
        }
        let size = |at: Option<usize>| at.and_then(|at| fields.get(at)).map_or(0, String::len);
        held += origins.len() * (size(username) + secret.len() + size(totp));
        if held > MAX_HELD {
            return Err(problem(format!("the row at line {line} repeats too much text for its many addresses")));
        }
        for origin in origins {
            let login = Login {
                origin: origin.clone(),
                username: value(username),
                password: secret.clone(),
                totp: Some(value(totp)).filter(|totp| !totp.trim().is_empty()),
            };
            match places.get(&(origin.clone(), login.username.clone())) {
                Some(&place) => {
                    let earlier = parsed.logins[place].totp.take();
                    parsed.logins[place] = Login { totp: login.totp.clone().or(earlier), ..login };
                }
                None => {
                    places.insert((origin, login.username.clone()), parsed.logins.len());
                    parsed.logins.push(login);
                }
            }
        }
    }
    Ok(parsed)
}

fn read_file(path: &Path) -> Result<String, CommandError> {
    let unreadable = |error: std::io::Error| problem(format!("cannot read {}: {error}", path.display()));
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(problem(format!("{} is not a file", path.display())));
    }
    let mut bytes = Vec::new();
    File::open(path).and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes)).map_err(unreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(problem(format!("{} is larger than {MAX_MEGABYTES} MB", path.display())));
    }
    String::from_utf8(bytes).map_err(|_| problem(format!("{} is not UTF-8 text", path.display())))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    added: u64,
    updated: u64,
    unchanged: u64,
    skipped: u64,
}

impl Counts {
    fn line(&self) -> String {
        format!("{} added, {} updated, {} unchanged, {} skipped", self.added, self.updated, self.unchanged, self.skipped)
    }
}

fn save_all(parsed: &Parsed, mut save: impl FnMut(&Login) -> Result<Saved, CommandError>) -> Result<Counts, CommandError> {
    let mut counts = Counts { skipped: parsed.skipped, ..Counts::default() };
    for login in &parsed.logins {
        match save(login) {
            Ok(Saved::Added) => counts.added += 1,
            Ok(Saved::Updated) => counts.updated += 1,
            Ok(Saved::Unchanged) => counts.unchanged += 1,
            Err(error) => {
                return Err(CommandError::new(error.code, format!("{}; so far {}", error.message, counts.line())).with_hint(error.hint));
            }
        }
    }
    Ok(counts)
}

fn compare_login(settings: &PageSettings, login: &Login) -> Result<Saved, CommandError> {
    let Some(entry) = existing_login(settings, &login.origin, &login.username) else {
        return Ok(Saved::Added);
    };
    let same_password = stored_secret(&entry.id, "password")?.as_ref() == Some(&login.password);
    let same_totp = login.totp.is_none() || stored_secret(&entry.id, "totp")? == login.totp;
    Ok(if same_password && same_totp { Saved::Unchanged } else { Saved::Updated })
}

fn import_file(settings: &mut PageSettings, args: &Value) -> Result<Value, CommandError> {
    let parsed = parse_logins(&read_file(&given_path(args)?)?)?;
    let counts = if flag(args, "dryRun", false) {
        save_all(&parsed, |login| compare_login(settings, login))
    } else {
        save_all(&parsed, |login| save_login(settings, login).map(|(_, saved)| saved))
    }?;
    Ok(json!({ "added": counts.added, "updated": counts.updated, "unchanged": counts.unchanged, "skipped": counts.skipped }))
}

fn export_text(vault: &[VaultEntry], read: impl Fn(&str, &str) -> Result<Option<String>, CommandError>) -> Result<String, CommandError> {
    let secret = |entry: &VaultEntry, field: &str| {
        read(&entry.id, field)?.ok_or_else(|| {
            CommandError::not_found(format!("the {field} of {} is missing from the keychain", entry.id))
                .with_hint(format!("vault_remove {}", entry.id))
        })
    };
    let mut out = EXPORT_HEADER.to_owned();
    for entry in vault {
        let password = secret(entry, "password")?;
        let totp = if entry.totp { secret(entry, "totp")? } else { String::new() };
        for (value, end) in [(&entry.origin, ","), (&entry.username, ","), (&password, ","), (&totp, "\r\n")] {
            write_field(&mut out, value);
            out.push_str(end);
        }
    }
    Ok(out)
}

fn create_private(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_new_file(path: &Path, content: impl FnOnce() -> Result<String, CommandError>) -> Result<(), CommandError> {
    let unwritable = |error: std::io::Error| problem(format!("cannot write {}: {error}", path.display()));
    let mut file = create_private(path).map_err(unwritable)?;
    let written = content().and_then(|content| file.write_all(content.as_bytes()).and_then(|()| file.sync_all()).map_err(unwritable));
    drop(file);
    written.map_err(|error| match std::fs::remove_file(path) {
        Ok(()) => error,
        Err(_) => CommandError::new(error.code, format!("{}; delete the partial file {}", error.message, path.display())),
    })
}

fn export_file(vault: &[VaultEntry], args: &Value) -> Result<Value, CommandError> {
    let path = given_path(args)?;
    write_new_file(&path, || export_text(vault, stored_secret))?;
    Ok(json!({ "path": path.display().to_string(), "logins": vault.len() }))
}

fn import() -> Command {
    let spec = CommandSpec {
        positionals: &["path"],
        params: vec![
            path_field("CSV file exported by another browser or password manager"),
            Field::optional("dryRun", "Count what would change without saving anything", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![
            Field::required("added", "Logins added", Shape::int_min(0)),
            Field::required("updated", "Logins whose password changed", Shape::int_min(0)),
            Field::required("unchanged", "Logins already saved", Shape::int_min(0)),
            Field::required("skipped", "Rows without a web address or a password", Shape::int_min(0)),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Import passwords from a CSV file",
            args: r#"{"path":"/tmp/passwords.csv"}"#,
            cli: "vault import /tmp/passwords.csv",
        }],
        ..vault_spec(
            "vault.import",
            &["vault", "import"],
            "Import passwords",
            "Save every login from a CSV file in the system keychain",
            "Only for people moving from another browser or password manager",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        if let Err(error) = person_only(ctx.caller, "import passwords") {
            return responder.fail(error);
        }
        vault_queue::change(ctx.browser, move |settings| import_file(settings, &args), |_browser, _app, counts| responder.result(counts));
    })
    .with_text(|value| {
        let count = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or_default();
        Counts { added: count("added"), updated: count("updated"), unchanged: count("unchanged"), skipped: count("skipped") }.line()
    })
}

fn export() -> Command {
    let spec = CommandSpec {
        positionals: &["path"],
        params: vec![path_field("CSV file to create")],
        output: Shape::object(vec![
            Field::required("path", "File that was written", Shape::string()),
            Field::required("logins", "Logins written", Shape::int_min(0)),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Export passwords to a CSV file",
            args: r#"{"path":"/tmp/passwords.csv"}"#,
            cli: "vault export /tmp/passwords.csv",
        }],
        ..vault_spec(
            "vault.export",
            &["vault", "export"],
            "Export passwords",
            "Write every saved login to an unencrypted CSV file; agents are always refused",
            "Only for people moving their logins to another machine or password manager",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        if let Err(error) = person_only(ctx.caller, "export passwords") {
            return responder.fail(error);
        }
        let vault = ctx.browser.settings.page.vault.clone();
        vault_queue::read(ctx.browser, move || export_file(&vault, &args), |_browser, _app, written| responder.result(written));
    })
    .with_text(|value| {
        let logins = value.get("logins").and_then(Value::as_u64).unwrap_or_default();
        format!("{logins} logins written to {}", value.get("path").and_then(Value::as_str).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(text: &str) -> Vec<Vec<String>> {
        read_records(text).unwrap_or_else(|error| panic!("{error}")).into_iter().map(|record| record.fields).collect()
    }

    fn logins(text: &str) -> Vec<(String, String, String, Option<String>)> {
        let parsed = parse_logins(text).unwrap_or_else(|error| panic!("{error}"));
        parsed.logins.into_iter().map(|login| (login.origin, login.username, login.password, login.totp)).collect()
    }

    fn refusal(text: &str) -> String {
        parse_logins(text).err().expect("the file is refused").message
    }

    fn login(origin: &str, username: &str, password: &str, totp: Option<&str>) -> (String, String, String, Option<String>) {
        (origin.into(), username.into(), password.into(), totp.map(str::to_owned))
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ow-csv-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_row_with_endless_addresses_and_a_huge_password_is_refused() {
        let addresses: String = (0..20_000).map(|index| format!("s{index}.test,")).collect();
        let text = format!("login_uri,username,password\n\"{addresses}\",ada,{}\n", "p".repeat(500_000));
        assert!(refusal(&text).contains("line 2"));
        let usual = format!("login_uri,username,password\n\"{addresses}\",ada,secret\n");
        assert_eq!(logins(&usual).len(), 20_000);
    }

    #[test]
    fn damaged_files_are_refused_or_read_without_a_crash() {
        let source = "\u{feff}name,url,login_uri,username,password,otpauth\r\nExample,https://example.com/login,\"a.test,b.test\",ada,\"p,\"\"1\",\r\n";
        let words: [&[u8]; 12] =
            [b"\"", b"\"\"", b",", b"\r", b"\n", b"\0", b"\xff", b"://", b"login_uri", b"password", b"[::1]", b",,,,,,,,,,"];
        let mut rng = crate::mutate::Rng::new(64);
        for _ in 0..crate::mutate::rounds(20_000) {
            let damaged = crate::mutate::mutate(&mut rng, source.as_bytes(), &words);
            if let Err(error) = parse_logins(&String::from_utf8_lossy(&damaged)) {
                assert!(!error.message.contains("p,\"1"), "{}", error.message);
            }
        }
        for piece in ["\"", ",", "\n", "\"\",", "a.test,", "\"a\n"] {
            let start = std::time::Instant::now();
            let _ = parse_logins(&format!("login_uri,password\n{}", piece.repeat(500_000 / piece.len())));
            assert!(start.elapsed().as_secs() < 3, "{piece:?} took {:?}", start.elapsed());
        }
    }

    #[test]
    fn quotes_commas_and_line_breaks_stay_inside_a_field() {
        assert_eq!(fields("a,\"b,\"\"c\"\"\"\r\n\"d\r\ne\nf\",g\n"), [["a", "b,\"c\""], ["d\r\ne\nf", "g"]]);
        assert_eq!(fields("a\"b, c \n"), [["a\"b", " c "]]);
    }

    #[test]
    fn a_byte_order_mark_blank_lines_and_a_missing_last_line_break_are_fine() {
        assert_eq!(fields("\u{feff}\"a\",b\r\n\r\n\nc,"), [["a", "b"], ["c", ""]]);
        assert_eq!(fields("a,\"\""), [["a", ""]]);
        assert!(fields("").is_empty());
    }

    #[test]
    fn broken_quotes_name_the_line_and_never_the_contents() {
        for (text, line) in [
            ("url,password\nexample.com,\"hunter-secret\nmore\n", "line 2"),
            ("url,password\n\"a\nb\",x\nexample.com,\"hunter\"-secret\n", "line 4"),
            ("url,password\nexample.com,hunter,secret\n", "line 2"),
        ] {
            let message = refusal(text);
            assert!(message.contains(line), "{message}");
            assert!(!message.contains("hunter") && !message.contains("secret"), "{message}");
        }
    }

    #[test]
    fn chrome_edge_and_brave_files_are_read() {
        let text = "name,url,username,password,note\nExample,https://example.com/login,ada,\"p,\"\"1\",hello\n";
        assert_eq!(logins(text), [login("https://example.com", "ada", "p,\"1", None)]);
    }

    #[test]
    fn safari_and_apple_passwords_files_are_read() {
        let otp = "otpauth://totp/Example:ada?secret=GEZDGNBVGY3TQOJQ&issuer=Example";
        let text = format!(
            "Title,URL,Username,Password,Notes,OTPAuth\nExample,https://example.com/,ada,p1,,{otp}\nOther,https://other.test/,ada,p2,,\n"
        );
        assert_eq!(logins(&text), [login("https://example.com", "ada", "p1", Some(otp)), login("https://other.test", "ada", "p2", None)]);
    }

    #[test]
    fn firefox_files_are_read() {
        let text = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\
            \"http://127.0.0.1:8080\",\"ada\",\"p1\",,\"http://127.0.0.1:8080\",\"{1}\",\"1\",\"2\",\"3\"\r\n";
        assert_eq!(logins(text), [login("http://127.0.0.1:8080", "ada", "p1", None)]);
    }

    #[test]
    fn bitwarden_files_are_read_with_every_address() {
        let text = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n\
            ,,login,Example,,,0,\"https://example.com/login,other.test,https://example.com/again\",ada,p1,GEZDGNBVGY3TQOJQ\n\
            ,,note,Memo,text,,0,,,,\n";
        let otp = Some("GEZDGNBVGY3TQOJQ");
        assert_eq!(logins(text), [login("https://example.com", "ada", "p1", otp), login("https://other.test", "ada", "p1", otp)]);
        assert_eq!(parse_logins(text).map(|parsed| parsed.skipped).unwrap_or_default(), 1);
    }

    #[test]
    fn one_password_files_are_read() {
        let text = "Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nExample,https://example.com,ada,p1,,false,false,,\n";
        assert_eq!(logins(text), [login("https://example.com", "ada", "p1", None)]);
    }

    #[test]
    fn commas_that_belong_to_an_address_do_not_split_it() {
        assert_eq!(
            split_addresses("https://maps.test/@12.5,45.6,15z,https://b.test"),
            ["https://maps.test/@12.5,45.6,15z", "https://b.test"]
        );
        assert_eq!(
            split_addresses("example.com,127.0.0.1:80,localhost:3000,androidapp://test.app"),
            ["example.com", "127.0.0.1:80", "localhost:3000", "androidapp://test.app"]
        );
        assert_eq!(logins("url,password\n\"https://example.com/a,b.test\",p\n"), [login("https://example.com", "", "p", None)]);
    }

    #[test]
    fn rows_without_an_address_or_a_password_are_skipped() {
        let parsed = parse_logins("url,username,password\nexample.com,ada\n,ada,p1\nandroid://x@test.app/,ada,p1\nexample.com,ada,p1\n");
        let parsed = parsed.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((parsed.logins.len(), parsed.skipped), (1, 3));
    }

    #[test]
    fn the_last_row_for_a_login_wins_and_keeps_its_two_factor_secret() {
        let text = "url,username,password,otpauth\nexample.com/a,ada,p1,SEED\nexample.com/b,ada,p2,\nexample.com,grace,p3,\n";
        assert_eq!(
            logins(text),
            [login("https://example.com", "ada", "p2", Some("SEED")), login("https://example.com", "grace", "p3", None)]
        );
    }

    #[test]
    fn unknown_headers_are_refused_without_being_quoted() {
        for text in ["https://example.com,ada,hunter\n", "url,username\nexample.com,ada\n", "title,password\nExample,hunter\n"] {
            let message = refusal(text);
            assert!(message.contains("web address column") && message.contains("password column"), "{message}");
            assert!(!message.contains("hunter") && !message.contains("example"), "{message}");
        }
        assert_eq!(refusal(""), "the file is empty");
    }

    #[test]
    fn files_that_are_too_large_or_not_text_are_refused() {
        let path = scratch("limits");
        let refused = |bytes: &[u8]| {
            std::fs::write(&path, bytes).expect("write the file");
            read_file(&path).err().map(|error| error.message).unwrap_or_default()
        };
        assert!(refused(&vec![b'a'; MAX_BYTES as usize + 1]).contains("larger than 10 MB"));
        assert!(refused(&vec![b'a'; MAX_BYTES as usize]).is_empty());
        let message = refused(b"url,password\nexample.com,hunter\xff\n");
        assert!(message.contains("not UTF-8") && !message.contains("hunter"), "{message}");
        let _ = std::fs::remove_file(&path);
        assert!(read_file(&path).is_err());
        assert!(read_file(&std::env::temp_dir()).is_err());
    }

    #[test]
    fn a_refusal_partway_reports_the_counts_so_far() {
        let parsed = parse_logins("url,username,password\na.test,ada,p1\nb.test,ada,p2\nc.test,ada,p3\n,,\n");
        let parsed = parsed.unwrap_or_else(|error| panic!("{error}"));
        let mut answers =
            vec![Err(CommandError::new(ErrorCode::NeedsHuman, "refused").with_hint("unlock")), Ok(Saved::Updated), Ok(Saved::Added)];
        let error = save_all(&parsed, |_| answers.pop().expect("an answer")).expect_err("the refusal is reported");
        assert_eq!(error.message, "refused; so far 1 added, 1 updated, 0 unchanged, 1 skipped");
        assert_eq!((error.code, error.hint.as_str()), (ErrorCode::NeedsHuman, "unlock"));
    }

    #[test]
    fn exported_values_are_read_back_unchanged() {
        let entry = |id: &str, username: &str, totp: bool| VaultEntry {
            id: id.into(),
            origin: format!("https://{id}.test"),
            username: username.into(),
            totp,
            last_used_ms: None,
        };
        let vault = [entry("a", "=ada,\"x\"", true), entry("b", " spaced ", false), entry("c", "", false)];
        let secret = |id: &str, field: &str| -> Result<Option<String>, CommandError> {
            Ok(Some(match (id, field) {
                (_, "totp") => "otpauth://totp/a?secret=GEZDGNBV".into(),
                ("a", _) => "line\r\nbreak\n\"quoted\"".into(),
                ("b", _) => "\u{feff}-1+1 \r".into(),
                _ => "\u{fc}\u{1f511}".into(),
            }))
        };
        let text = export_text(&vault, secret).unwrap_or_else(|error| panic!("{error}"));
        assert!(text.starts_with("url,username,password,otpauth\r\nhttps://a.test,"), "{text}");
        assert_eq!(
            logins(&text),
            [
                login("https://a.test", "=ada,\"x\"", "line\r\nbreak\n\"quoted\"", Some("otpauth://totp/a?secret=GEZDGNBV")),
                login("https://b.test", " spaced ", "\u{feff}-1+1 \r", None),
                login("https://c.test", "", "\u{fc}\u{1f511}", None),
            ]
        );
        assert!(export_text(&vault, |_, _| Ok(None)).is_err());
    }

    #[test]
    fn a_failed_export_leaves_no_file_and_an_existing_file_is_kept() {
        let path = scratch("export");
        let failed = write_new_file(&path, || export_text(&[VaultEntry::default()], |_, _| Err(problem("locked"))));
        assert_eq!(failed.expect_err("the secret is refused").message, "locked");
        assert!(!path.exists());
        write_new_file(&path, || Ok("first".into())).unwrap_or_else(|error| panic!("{error}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).map(|meta| meta.permissions().mode() & 0o777).unwrap_or_default(), 0o600);
        }
        assert!(write_new_file(&path, || Ok("second".into())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), "first");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn paths_are_absolute_or_under_home() {
        let given = |path: &str| given_path(&json!({ "path": path }));
        assert_eq!(given("~/x.csv").ok(), Some(orbweave_sys::paths::home_dir().join("x.csv")));
        let absolute = scratch("absolute");
        assert_eq!(given(&absolute.display().to_string()).ok(), Some(absolute));
        for path in ["x.csv", "./x.csv", "~", "~ada/x.csv", ""] {
            assert!(given(path).is_err(), "{path}");
        }
    }
}
