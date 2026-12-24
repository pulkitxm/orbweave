use serde_json::json;

use crate::command::{CommandSpec, Effects, Example, Group, Permission, Surfaces};
use crate::registry::Registry;
use crate::shape::{Field, Shape};

const WAIT_STATES: &[&str] = &["none", "load", "idle"];
const BACKUP_PARTS: &[&str] = &["settings", "spaces", "history", "cookies"];

pub fn sample() -> Registry {
    let mut registry = Registry::new("orbweave");
    for group in groups() {
        registry.add_group(group).unwrap();
    }
    for spec in commands() {
        registry.add(spec).unwrap();
    }
    registry
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "tab", title: "Tabs", summary: "Open, find, capture and close tabs" },
        Group { name: "page", title: "Pages", summary: "Read and act on the page inside a tab" },
        Group { name: "space", title: "Spaces", summary: "Switch between and inspect Spaces" },
        Group { name: "history", title: "History", summary: "Search what was visited" },
        Group { name: "backup", title: "Backup", summary: "Save browser data to a backup target" },
        Group { name: "settings", title: "Settings", summary: "Change browser preferences" },
    ]
}

fn tab_id_optional() -> Field {
    Field::optional("tab_id", "Tab to act on; defaults to the agent's current tab", Shape::string())
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        tab_open(),
        tab_close(),
        tab_list(),
        tab_screenshot(),
        tab_focus(),
        page_navigate(),
        page_snapshot(),
        page_click(),
        page_fill(),
        page_extract(),
        page_eval(),
        space_switch(),
        space_list(),
        history_search(),
        backup_run(),
        settings_set(),
    ]
}

fn tab_open() -> CommandSpec {
    CommandSpec {
        id: "tab.open",
        title: "Open tab",
        summary: "Open a URL in a new tab that shares the Space's logins",
        when_to_use: "Use when a task needs a page that is not open yet",
        group: "tab",
        cli: &["tab", "open"],
        positionals: &["url"],
        params: vec![
            Field::required("url", "Address to load", Shape::formatted("uri")),
            Field::optional("background", "Open as a hidden agent tab instead of showing it", Shape::Bool).with_default(json!(true)),
            Field::optional("space", "Space to open in; defaults to the active Space", Shape::string()),
            Field::optional("wait_until", "Load state to wait for", Shape::one_of(WAIT_STATES)).with_default(json!("load")),
        ],
        output: Shape::object(vec![
            Field::required("tab_id", "Handle of the new tab", Shape::string()),
            Field::required("url", "Final URL after redirects", Shape::string()),
            Field::required("title", "Document title", Shape::string()),
        ]),
        permission: Permission::Interact,
        effects: Effects { open_world: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: Some("Mod+T"),
        examples: &[
            Example {
                summary: "Open documentation in a hidden tab",
                args: r#"{"url":"https://example.com/docs"}"#,
                cli: "tab open https://example.com/docs",
            },
            Example {
                summary: "Open a page in the work Space and show it",
                args: r#"{"url":"https://example.com","space":"work","background":false}"#,
                cli: "tab open https://example.com --space work --no-background",
            },
        ],
    }
}

fn tab_close() -> CommandSpec {
    CommandSpec {
        id: "tab.close",
        title: "Close tabs",
        summary: "Close one or more tabs",
        when_to_use: "Use when you are done with tabs you opened",
        group: "tab",
        cli: &["tab", "close"],
        positionals: &["tab_ids"],
        params: vec![Field::required("tab_ids", "Handles of the tabs to close", Shape::array_len(Shape::string(), 1, Some(100)))],
        output: Shape::object(vec![Field::required("closed", "Handles that were closed", Shape::array(Shape::string()))]),
        permission: Permission::Interact,
        effects: Effects { destructive: true, idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: Some("Mod+W"),
        examples: &[Example { summary: "Close two tabs", args: r#"{"tab_ids":["t_1","t_2"]}"#, cli: "tab close t_1 t_2" }],
    }
}

fn tab_list() -> CommandSpec {
    CommandSpec {
        id: "tab.list",
        title: "List tabs",
        summary: "List tabs with their handles, titles and URLs",
        when_to_use: "Use when you need a tab handle or want to see what is open",
        group: "tab",
        cli: &["tab", "list"],
        positionals: &[],
        params: vec![
            Field::optional("scope", "Which tabs to include", Shape::one_of(&["mine", "user", "all"])).with_default(json!("mine")),
            Field::optional("query", "Only tabs whose title or URL contains this text", Shape::string()),
            Field::optional("limit", "Maximum number of tabs", Shape::int_range(1, 500)).with_default(json!(50)),
        ],
        output: Shape::object(vec![Field::required(
            "tabs",
            "Matching tabs",
            Shape::array(Shape::object(vec![
                Field::required("id", "Tab handle", Shape::string()),
                Field::required("title", "Document title", Shape::string()),
                Field::required("url", "Current URL", Shape::string()),
                Field::required("sleeping", "Whether the tab is asleep", Shape::Bool),
            ])),
        )]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Find every tab about invoices",
            args: r#"{"scope":"all","query":"invoice"}"#,
            cli: "tab list --scope all --query invoice",
        }],
    }
}

fn tab_screenshot() -> CommandSpec {
    CommandSpec {
        id: "tab.screenshot",
        title: "Screenshot tab",
        summary: "Capture a tab, including hidden agent tabs, as an image",
        when_to_use: "Use when you must check layout or visuals; read text with page.extract instead",
        group: "tab",
        cli: &["tab", "screenshot"],
        positionals: &["tab_id"],
        params: vec![
            Field::required("tab_id", "Tab to capture", Shape::string()),
            Field::optional("format", "Encoded image format", Shape::one_of(&["png", "jpeg"])).with_default(json!("png")),
            Field::optional("quality", "JPEG quality", Shape::int_range(1, 100)),
            Field::optional("max_width", "Downscale so the image is at most this wide", Shape::int_range(16, 8192)),
            Field::optional("full_page", "Capture the whole scrollable page", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![
            Field::required("tab_id", "Tab that was captured", Shape::string()),
            Field::required("width", "Pixel width", Shape::int_min(0)),
            Field::required("height", "Pixel height", Shape::int_min(0)),
            Field::required("mime_type", "MIME type of the image", Shape::string()),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: Some("Mod+Shift+2"),
        examples: &[Example {
            summary: "Capture a background tab as a small JPEG",
            args: r#"{"tab_id":"t_1","format":"jpeg","quality":80,"max_width":1024}"#,
            cli: "tab screenshot t_1 --format jpeg --quality 80 --max-width=1024",
        }],
    }
}

fn tab_focus() -> CommandSpec {
    CommandSpec {
        id: "tab.focus",
        title: "Show tab",
        summary: "Bring a tab to the front of the user's window",
        when_to_use: "Use only when the user asked to see a tab",
        group: "tab",
        cli: &["tab", "focus"],
        positionals: &["tab_id"],
        params: vec![Field::required("tab_id", "Tab to show", Shape::string())],
        output: Shape::object(vec![Field::required("tab_id", "Tab now in front", Shape::string())]),
        permission: Permission::Navigate,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::PALETTE_AND_AGENT,
        shortcut: None,
        examples: &[Example { summary: "Show a finished agent tab to the user", args: r#"{"tab_id":"t_9"}"#, cli: "tab focus t_9" }],
    }
}

fn page_navigate() -> CommandSpec {
    CommandSpec {
        id: "page.navigate",
        title: "Navigate",
        summary: "Load a URL in an existing tab",
        when_to_use: "Use when you already have a tab and want another page in it",
        group: "page",
        cli: &["page", "navigate"],
        positionals: &["url"],
        params: vec![
            Field::required("url", "Address to load", Shape::formatted("uri")),
            tab_id_optional(),
            Field::optional("wait_until", "Load state to wait for", Shape::one_of(WAIT_STATES)).with_default(json!("load")),
        ],
        output: Shape::object(vec![
            Field::required("url", "Final URL after redirects", Shape::string()),
            Field::required("status", "HTTP status of the main document", Shape::int_range(0, 999)),
            Field::required("title", "Document title", Shape::string()),
        ]),
        permission: Permission::Interact,
        effects: Effects { open_world: true, ..Effects::WRITE },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Go to the login page without waiting for subresources",
            args: r#"{"url":"https://example.com/login","tab_id":"t_1","wait_until":"none"}"#,
            cli: "page navigate https://example.com/login --tab-id t_1 --wait-until none",
        }],
    }
}

fn page_snapshot() -> CommandSpec {
    CommandSpec {
        id: "page.snapshot",
        title: "Snapshot page",
        summary: "Describe the page as an outline with stable element refs",
        when_to_use: "Use when you need to see what is on a page before acting; prefer page.extract for reading",
        group: "page",
        cli: &["page", "snapshot"],
        positionals: &[],
        params: vec![
            tab_id_optional(),
            Field::optional("interactive", "Only list elements you can act on", Shape::Bool).with_default(json!(true)),
            Field::optional("selector", "Limit the outline to this CSS selector", Shape::string()),
            Field::optional("max_depth", "Deepest level to include", Shape::int_range(1, 64)),
        ],
        output: Shape::object(vec![
            Field::required("snapshot_id", "Id to diff against later", Shape::string()),
            Field::required("text", "Outline, one node per line", Shape::string()),
            Field::required("truncated", "Whether the outline was cut short", Shape::Bool),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Outline the whole page, not only controls",
            args: r#"{"tab_id":"t_1","interactive":false}"#,
            cli: "page snapshot --tab-id t_1 --no-interactive",
        }],
    }
}

fn page_click() -> CommandSpec {
    CommandSpec {
        id: "page.click",
        title: "Click",
        summary: "Click an element after waiting until it can be clicked",
        when_to_use: "Use when you know the element ref or selector to press",
        group: "page",
        cli: &["page", "click"],
        positionals: &["target"],
        params: vec![
            Field::required("target", "Element ref such as e12, or a CSS selector", Shape::text(1, 2000)),
            tab_id_optional(),
            Field::optional("button", "Mouse button", Shape::one_of(&["left", "middle", "right"])).with_default(json!("left")),
            Field::optional("count", "Number of clicks", Shape::int_range(1, 3)).with_default(json!(1)),
            Field::optional("native", "Send OS input events instead of DOM events", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![
            Field::required("navigated", "Whether the click caused a navigation", Shape::Bool),
            Field::required("diff", "What changed on the page", Shape::string()),
        ]),
        permission: Permission::Interact,
        effects: Effects::WRITE,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Double click a row",
            args: r#"{"target":"e12","tab_id":"t_1","count":2}"#,
            cli: "page click e12 --tab-id t_1 --count 2",
        }],
    }
}

fn page_fill() -> CommandSpec {
    CommandSpec {
        id: "page.fill",
        title: "Fill field",
        summary: "Replace the value of an input the way a person typing would",
        when_to_use: "Use when a form field needs text",
        group: "page",
        cli: &["page", "fill"],
        positionals: &["target", "text"],
        params: vec![
            Field::required("target", "Element ref such as e7, or a CSS selector", Shape::text(1, 2000)),
            Field::required("text", "Text to put in the field", Shape::string()),
            tab_id_optional(),
            Field::optional("submit", "Press Enter afterwards", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![Field::required("diff", "What changed on the page", Shape::string())]),
        permission: Permission::Interact,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Fill the title and submit",
            args: r#"{"target":"e7","text":"Crash on resume","submit":true}"#,
            cli: "page fill e7 \"Crash on resume\" --submit",
        }],
    }
}

fn page_extract() -> CommandSpec {
    CommandSpec {
        id: "page.extract",
        title: "Extract content",
        summary: "Read page content as text, markdown, links, tables or selected fields",
        when_to_use: "Use when you need information from a page; it costs far fewer tokens than a screenshot",
        group: "page",
        cli: &["page", "extract"],
        positionals: &[],
        params: vec![
            tab_id_optional(),
            Field::optional("kind", "What to extract", Shape::one_of(&["text", "markdown", "links", "tables"]))
                .with_default(json!("markdown")),
            Field::optional("fields", "Map of output names to CSS selectors; overrides kind", Shape::map(Shape::string())),
            Field::optional("max_chars", "Cut the result at this many characters", Shape::int_range(100, 200_000))
                .with_default(json!(8000)),
        ],
        output: Shape::object(vec![
            Field::required("content", "Extracted content", Shape::Any),
            Field::required("truncated", "Whether the content was cut short", Shape::Bool),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[
            Example {
                summary: "Read an article as markdown",
                args: r#"{"tab_id":"t_1","max_chars":3000}"#,
                cli: "page extract --tab-id t_1 --max-chars 3000",
            },
            Example {
                summary: "Pull a product name and price",
                args: r#"{"fields":{"name":"h1","price":".price"}}"#,
                cli: "page extract --fields '{\"name\":\"h1\",\"price\":\".price\"}'",
            },
        ],
    }
}

fn page_eval() -> CommandSpec {
    CommandSpec {
        id: "page.eval",
        title: "Evaluate script",
        summary: "Run a JavaScript function body in the page and return its result",
        when_to_use: "Use as a last resort when no other command reads or does what you need",
        group: "page",
        cli: &["page", "eval"],
        positionals: &["script"],
        params: vec![
            Field::required("script", "Function body; may use await and return", Shape::text(1, 100_000)),
            Field::optional("args", "Values passed as arguments", Shape::array(Shape::Any)),
            tab_id_optional(),
        ],
        output: Shape::object(vec![Field::required("value", "Returned value", Shape::Any)]),
        permission: Permission::Sensitive,
        effects: Effects { open_world: true, ..Effects::WRITE },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[
            Example {
                summary: "Read the document title",
                args: r#"{"script":"return document.title","tab_id":"t_1"}"#,
                cli: "page eval 'return document.title' --tab-id t_1",
            },
            Example {
                summary: "Pass arguments as one JSON object",
                args: r#"{"script":"return arguments[0] * 2","args":[21]}"#,
                cli: "page eval --json-args '{\"script\":\"return arguments[0] * 2\",\"args\":[21]}'",
            },
        ],
    }
}

fn space_switch() -> CommandSpec {
    CommandSpec {
        id: "space.switch",
        title: "Switch Space",
        summary: "Make a Space the active one in the front window",
        when_to_use: "Use only when the user asked to change what they see",
        group: "space",
        cli: &["space", "switch"],
        positionals: &["space_id"],
        params: vec![Field::required("space_id", "Space to activate", Shape::string())],
        output: Shape::object(vec![Field::required("active_space", "Space now active", Shape::string())]),
        permission: Permission::Navigate,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: Some("Ctrl+Shift+S"),
        examples: &[Example {
            summary: "Switch to the personal Space",
            args: r#"{"space_id":"s_personal"}"#,
            cli: "space switch s_personal",
        }],
    }
}

fn space_list() -> CommandSpec {
    CommandSpec {
        id: "space.list",
        title: "List Spaces",
        summary: "List Spaces with their ids and names",
        when_to_use: "Use when you need a Space id for another command",
        group: "space",
        cli: &["space", "list"],
        positionals: &[],
        params: vec![],
        output: Shape::object(vec![Field::required(
            "spaces",
            "All Spaces",
            Shape::array(Shape::object(vec![
                Field::required("id", "Space id", Shape::string()),
                Field::required("name", "Display name", Shape::string()),
                Field::required("ephemeral", "Whether its data is thrown away on close", Shape::Bool),
            ])),
        )]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "List Spaces", args: "{}", cli: "space list" }],
    }
}

fn history_search() -> CommandSpec {
    CommandSpec {
        id: "history.search",
        title: "Search history",
        summary: "Search visited pages by title and URL",
        when_to_use: "Use when the user refers to a page they saw before",
        group: "history",
        cli: &["history", "search"],
        positionals: &["query"],
        params: vec![
            Field::required("query", "Words to look for", Shape::text(1, 200)),
            Field::optional("since", "Only visits after this Unix time in milliseconds", Shape::num_range(0.0, 1.0e15)),
            Field::optional("limit", "Maximum number of visits", Shape::int_range(1, 1000)).with_default(json!(20)),
        ],
        output: Shape::object(vec![Field::required(
            "visits",
            "Matching visits, newest first",
            Shape::array(Shape::object(vec![
                Field::required("title", "Page title", Shape::string()),
                Field::required("url", "Page URL", Shape::string()),
                Field::required("visited_at", "Unix time in milliseconds", Shape::number()),
            ])),
        )]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::PALETTE_AND_AGENT,
        shortcut: Some("Mod+Y"),
        examples: &[Example {
            summary: "Find a pricing page seen this year",
            args: r#"{"query":"pricing","since":1767225600000,"limit":5}"#,
            cli: "history search pricing --since 1767225600000 --limit 5",
        }],
    }
}

fn backup_run() -> CommandSpec {
    CommandSpec {
        id: "backup.run",
        title: "Back up now",
        summary: "Write a backup bundle to a configured target",
        when_to_use: "Use when the user wants a fresh backup before a risky change",
        group: "backup",
        cli: &["backup", "run"],
        positionals: &[],
        params: vec![
            Field::optional("target", "Target name from backup settings; defaults to the first", Shape::string()),
            Field::optional("include", "Parts of the browser data to include", Shape::array(Shape::one_of(BACKUP_PARTS)))
                .with_default(json!(["settings", "spaces", "history"])),
            Field::optional("encrypt", "Seal the bundle with OS encryption", Shape::Bool).with_default(json!(true)),
        ],
        output: Shape::object(vec![
            Field::required("path", "Where the bundle was written", Shape::string()),
            Field::required("bytes", "Bundle size", Shape::int_min(0)),
            Field::required("encrypted", "Whether the bundle is sealed", Shape::Bool),
        ]),
        permission: Permission::Manage,
        effects: Effects { open_world: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example {
            summary: "Back up settings and Spaces to iCloud Drive",
            args: r#"{"target":"icloud","include":["settings","spaces"]}"#,
            cli: "backup run --target icloud --include settings --include spaces",
        }],
    }
}

fn settings_set() -> CommandSpec {
    CommandSpec {
        id: "settings.set",
        title: "Change setting",
        summary: "Set one preference by its dotted key",
        when_to_use: "Use when the user asks to change how the browser behaves",
        group: "settings",
        cli: &["settings", "set"],
        positionals: &["key", "value"],
        params: vec![
            Field::required("key", "Dotted setting key such as appearance.theme", Shape::text(1, 200)),
            Field::required("value", "New value as JSON; bare words are strings", Shape::Any),
        ],
        output: Shape::object(vec![
            Field::required("key", "Setting that changed", Shape::string()),
            Field::required("value", "Value now in effect", Shape::Any),
        ]),
        permission: Permission::Admin,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[
            Example {
                summary: "Use the dark theme",
                args: r#"{"key":"appearance.theme","value":"dark"}"#,
                cli: "settings set appearance.theme dark",
            },
            Example {
                summary: "Sleep idle tabs after half an hour",
                args: r#"{"key":"tabs.sleep_after_minutes","value":30}"#,
                cli: "settings set tabs.sleep_after_minutes 30",
            },
        ],
    }
}
