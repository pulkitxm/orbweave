globalThis.OrbSettingsFields = [
  {
    "id": "general",
    "title": "General",
    "fields": [
      { "key": "general.default_search", "type": "engine", "label": "Search engine", "hint": "Used by the command bar for plain text." },
      { "key": "general.restore_session", "type": "toggle", "label": "Restore tabs on launch", "hint": "When off, tabs under Today move to the archive at launch. Pinned tabs always stay." },
      { "key": "general.auto_peek", "type": "toggle", "label": "Open links from pinned tabs in peek", "hint": "Links to other sites open over the pinned tab." },
      { "key": "general.system_context_menu", "type": "toggle", "label": "Use the system right-click menu", "hint": "Show the web engine menu instead of the orbweave menu. Shift and right-click always shows it." },
      { "key": "general.new_tab_url", "type": "text", "label": "New tab page", "placeholder": "Start page", "hint": "Address a new window opens. Leave empty for the start page." },
      { "key": "general.ask_where_to_save", "type": "toggle", "label": "Ask where to save downloads", "hint": "Choose a place for every file you download or save as PDF. Agents are never asked." },
      { "key": "general.downloads_dir", "type": "text", "nullable": true, "label": "Downloads folder", "placeholder": "System Downloads folder", "hint": "Where your downloads and saved pages go." },
      { "key": "general.spell_check", "type": "toggle", "label": "Check spelling as you type", "hint": "Underline misspelled words in text fields. On Windows a change applies when a page next loads." },
      { "key": "general.translate_to", "type": "text", "label": "Translate pages to", "placeholder": "System language", "hint": "Language code such as en or pt-BR. Leave empty to use your system language. Pages are translated on this computer." },
      { "key": "general.user_agent", "type": "text", "nullable": true, "label": "User agent", "placeholder": "Web engine default", "hint": "How the browser names itself to sites. Applies to tabs opened or woken after the change." }
    ]
  },
  {
    "id": "search",
    "title": "Search engines",
    "fields": [
      { "key": "search_engines", "type": "panel", "label": "Search engines", "hint": "Type a keyword and a space in the command bar to search with that engine." }
    ]
  },
  {
    "id": "appearance",
    "title": "Appearance",
    "fields": [
      { "key": "appearance.mode", "type": "select", "label": "Light or dark", "options": [{ "value": "system", "label": "Match system" }, { "value": "light", "label": "Light" }, { "value": "dark", "label": "Dark" }], "hint": "Colors of orbweave and of sites that support both." },
      { "key": "appearance.sidebar_side", "type": "select", "label": "Sidebar position", "options": [{ "value": "left", "label": "Left" }, { "value": "right", "label": "Right" }], "hint": "The side of the window that holds your tabs." },
      { "key": "appearance.sidebar_width", "type": "number", "label": "Sidebar width", "min": 200, "max": 400, "unit": "px", "hint": "You can also drag the edge of the sidebar." },
      { "key": "appearance.sidebar_hidden", "type": "toggle", "label": "Hide sidebar", "hint": "Show it again with the sidebar shortcut." },
      { "key": "appearance.show_url_bar", "type": "toggle", "label": "Show address in sidebar", "hint": "The address of the current tab, above your tabs." },
      { "key": "appearance.motion", "type": "select", "label": "Animations", "options": [{ "value": "system", "label": "Match system" }, { "value": "full", "label": "Full" }, { "value": "reduced", "label": "Reduced" }, { "value": "off", "label": "Off" }], "hint": "Reduced keeps fades and drops movement; off removes every animation." }
    ]
  },
  {
    "id": "tabs",
    "title": "Tabs",
    "fields": [
      { "key": "tabs.sleep_enabled", "type": "toggle", "label": "Put inactive tabs to sleep", "hint": "A sleeping tab frees its memory and loads again when you open it." },
      { "key": "tabs.sleep_after_minutes", "type": "number", "label": "Sleep after", "min": 1, "max": 720, "unit": "min", "hint": "How long a tab stays hidden before it sleeps." },
      { "key": "tabs.max_awake_tabs", "type": "number", "label": "Most awake tabs", "min": 1, "max": 100, "hint": "Above this, the tab hidden longest sleeps first." },
      { "key": "tabs.never_sleep_audible", "type": "toggle", "label": "Keep tabs playing audio awake", "hint": "Music and calls keep playing in hidden tabs." },
      { "key": "tabs.never_sleep_pinned", "type": "toggle", "label": "Keep pinned tabs awake", "hint": "Pinned tabs stay loaded and use more memory." },
      { "key": "tabs.archive_enabled", "type": "toggle", "label": "Archive idle Today tabs", "hint": "Tabs under Today that you stopped using leave the sidebar. Find them again in the Library." },
      { "key": "tabs.archive_after_hours", "type": "select", "label": "Archive after", "options": [{ "value": 12, "label": "12 hours" }, { "value": 24, "label": "24 hours" }, { "value": 168, "label": "7 days" }, { "value": 720, "label": "30 days" }], "hint": "How long a Today tab stays unused before it is archived." },
      { "key": "tabs.archive_keep_days", "type": "number", "label": "Keep archive for", "min": 1, "max": 365, "unit": "days", "hint": "Older archived tabs are deleted." },
      { "key": "tabs.lazy_restore", "type": "toggle", "label": "Load restored tabs when opened", "hint": "When off, tabs of the current Space load at launch, up to the most awake tabs." }
    ]
  },
  {
    "id": "privacy",
    "title": "Privacy",
    "fields": [
      { "key": "privacy.https_upgrade", "type": "toggle", "label": "Upgrade to HTTPS", "hint": "Open sites over HTTPS when they support it, and over HTTP when they do not." },
      { "key": "privacy.block_trackers", "type": "toggle", "label": "Block trackers and ads", "hint": "Shields: use the filter lists below on every tab." },
      { "key": "privacy.cosmetic_filtering", "type": "toggle", "label": "Hide ad placeholders", "hint": "Hide the empty boxes left where ads were blocked." },
      {
        "key": "privacy.filter_lists",
        "type": "list",
        "shape": "records",
        "label": "Filter lists",
        "hint": "Lists of ads and trackers that Shields blocks.",
        "add": "Add list",
        "switch": "enabled",
        "columns": [
          { "name": "name", "label": "List name", "kind": "text", "pattern": "^[A-Za-z0-9_-]{1,40}$", "error": "Use letters, digits, - and _ in the name" },
          { "name": "url", "label": "List address", "kind": "text", "pattern": "^https:/{2}\\S+$", "error": "Use an address that starts with https" }
        ]
      },
      { "key": "privacy.block_cookie_notices", "type": "toggle", "label": "Block cookie notices", "hint": "Hide cookie banners with the EasyList Cookie List. A few sites need an answer to work: put Shields down there." },
      { "key": "privacy.filter_update_hours", "type": "number", "label": "Update filter lists every", "min": 1, "max": 720, "unit": "hours", "hint": "Lists older than this are downloaded again." },
      {
        "key": "privacy.shields_off",
        "type": "list",
        "shape": "strings",
        "label": "Sites without Shields",
        "hint": "Ads, trackers and cookie notices are allowed on these sites.",
        "add": "Add site",
        "columns": [{ "name": "site", "label": "Site without Shields", "kind": "site", "placeholder": "example.com", "error": "Enter a site such as example.com" }]
      },
      { "key": "privacy.clean_links", "type": "toggle", "label": "Remove tracking from links", "hint": "Strip click IDs such as utm_ and fbclid, and skip known tracking redirects." },
      { "key": "privacy.fingerprint_protection", "type": "toggle", "label": "Block fingerprinting", "hint": "Give each site slightly different canvas, WebGL and audio readouts so they cannot track you across sites." },
      { "key": "privacy.global_privacy_control", "type": "toggle", "label": "Send Global Privacy Control", "hint": "Tell sites not to sell or share your data." },
      { "key": "privacy.trim_referrer", "type": "toggle", "label": "Trim the referrer", "hint": "Tell other sites which site you came from, never the full address." },
      { "key": "privacy.block_third_party_cookies", "type": "toggle", "label": "Block third-party cookies", "hint": "Stop sites embedded in a page from tracking you with cookies.", "on": ["linux", "windows"], "notes": { "macos": "Always on in macOS." } },
      { "key": "privacy.safe_browsing", "type": "toggle", "label": "Warn about dangerous sites", "hint": "Show a warning before a reported phishing or malware site opens." },
      { "key": "privacy.webrtc", "type": "select", "label": "WebRTC addresses", "options": [{ "value": "default", "label": "Engine default" }, { "value": "proxied_only", "label": "Relays only" }], "hint": "Make calls go through a relay server so a site cannot read your network addresses. Calls on sites without a relay stop working. Applies when a page next loads.", "on": ["macos", "windows"], "notes": { "linux": "Not needed on Linux: pages there have no WebRTC." } },
      { "key": "privacy.autoplay", "type": "select", "label": "Autoplay", "options": [{ "value": "allow", "label": "Allow" }, { "value": "block_audible", "label": "Block sound" }, { "value": "block", "label": "Block all" }], "hint": "What media may start before you click. Applies when a page next loads, on macOS in tabs opened or woken after the change. On Windows, Allow applies after a restart." },
      {
        "key": "privacy.forget_on_close",
        "type": "list",
        "shape": "strings",
        "label": "Sites to forget when closed",
        "hint": "When the last tab of a site in a Space closes, its cookies and storage in that Space are removed.",
        "add": "Add site",
        "columns": [{ "name": "site", "label": "Site to forget", "kind": "site", "placeholder": "example.com", "error": "Enter a site such as example.com" }]
      },
      { "key": "privacy.record_history", "type": "toggle", "label": "Record history", "hint": "Remember the pages you visit so you can search them." },
      { "key": "privacy.clear_history_on_exit", "type": "toggle", "label": "Clear history on quit", "hint": "Delete every visit in every Space each time orbweave quits." }
    ]
  },
  {
    "id": "passwords",
    "title": "Passwords",
    "fields": [
      { "key": "page.save_passwords", "type": "toggle", "label": "Offer to save passwords", "hint": "Ask after you sign in to a site with a login that is not saved." },
      { "key": "page.autofill_passwords", "type": "toggle", "label": "Fill saved passwords", "hint": "Offer your saved logins on sign-in pages." },
      {
        "key": "page.never_save",
        "type": "list",
        "shape": "strings",
        "label": "Sites that are never saved",
        "hint": "orbweave does not offer to save a password on these sites.",
        "add": "Add site",
        "columns": [{ "name": "site", "label": "Site that is never saved", "kind": "origin", "placeholder": "example.com", "error": "Enter a site such as example.com" }]
      },
      { "key": "page.vault", "type": "panel", "label": "Saved logins", "hint": "Show, copy or remove the logins you saved." }
    ]
  },
  {
    "id": "autofill",
    "title": "Addresses and cards",
    "fields": [
      { "key": "page.autofill_addresses", "type": "toggle", "label": "Fill saved addresses", "hint": "Offer your addresses in forms that ask for one." },
      { "key": "page.autofill_cards", "type": "toggle", "label": "Fill saved cards", "hint": "Offer your cards on secure payment pages. You always type the security code." },
      { "key": "page.profiles", "type": "panel", "label": "Saved addresses", "hint": "Edit or remove an address, or add one below." },
      { "key": "page.cards", "type": "panel", "label": "Saved cards", "hint": "To keep a saved number, leave the card number empty while you edit the card." }
    ]
  },
  {
    "id": "shortcuts",
    "title": "Shortcuts",
    "fields": [
      { "key": "general.shortcuts", "type": "panel", "label": "Keyboard shortcuts", "hint": "Type new keys for a command, or clear them to remove the shortcut." }
    ]
  },
  {
    "id": "boosts",
    "title": "Boosts",
    "fields": [
      { "key": "boosts", "type": "panel", "label": "Boosts", "hint": "A Boost changes how one site looks with your own CSS or JavaScript." }
    ]
  },
  {
    "id": "agents",
    "title": "Agents",
    "fields": [
      { "key": "agents.enabled", "type": "toggle", "label": "Allow agents", "hint": "Agents connect through the CLI, MCP or HTTP." },
      { "key": "agents.default_access", "type": "select", "label": "Default access", "options": [{ "value": "full", "label": "Full" }, { "value": "read_only", "label": "Read only" }, { "value": "off", "label": "Off" }], "hint": "What agents may do in a Space without its own choice." },
      { "key": "agents.confirm_sensitive", "type": "toggle", "label": "Ask before sensitive actions", "hint": "You approve steps such as changing settings, deleting data or reading cookies." },
      {
        "key": "agents.space_confirm",
        "type": "list",
        "shape": "map",
        "label": "Approval per Space",
        "hint": "Overrides the choice above in one Space or in every Space.",
        "add": "Add rule",
        "columns": [
          { "name": "space", "label": "Space for the approval rule", "kind": "space", "every": true, "error": "Pick a Space" },
          { "name": "level", "label": "When to ask", "kind": "select", "options": [{ "value": "sensitive", "label": "Sensitive actions" }, { "value": "always", "label": "Always" }, { "value": "never", "label": "Never" }], "error": "Pick when to ask" }
        ]
      },
      { "key": "agents.show_activity", "type": "toggle", "label": "Show agent activity", "hint": "Show which agents work and what they do in the sidebar." },
      { "key": "agents.background_tabs", "type": "toggle", "label": "Run agent tabs in the background", "hint": "When off, agents open tabs in front of you." },
      { "key": "agents.port", "type": "number", "label": "HTTP port", "min": 0, "max": 65535, "hint": "0 picks a free port. The HTTP server moves to a new port at once." },
      { "key": "page.max_parallel", "type": "number", "label": "Most tabs at once", "min": 1, "max": 16, "unit": "tabs", "hint": "How many tabs one agent call may work in at the same time." },
      { "key": "page.page_world_eval", "type": "toggle", "label": "Let agents run scripts as the page", "hint": "Agent scripts can then read and change the page's own JavaScript." },
      {
        "key": "page.upload_roots",
        "type": "list",
        "shape": "strings",
        "label": "Folders agents may upload from",
        "hint": "When the list is empty, agents may upload any file you can read.",
        "add": "Add folder",
        "columns": [{ "name": "folder", "label": "Upload folder", "kind": "text", "pattern": "^(/|[A-Za-z]:[\\\\/])", "error": "Enter the full path of a folder" }]
      },
      {
        "key": "env.cookie_value_spaces",
        "type": "list",
        "shape": "strings",
        "label": "Spaces with readable cookies",
        "hint": "Agents can read cookie values, which include your logins, in these Spaces.",
        "add": "Add Space",
        "columns": [{ "name": "space", "label": "Space with readable cookies", "kind": "space", "error": "Pick a Space" }]
      },
      { "key": "env.block_agent_ads", "type": "toggle", "label": "Block ads in agent tabs", "hint": "Block ads and trackers for agents even when Shields are off." },
      { "key": "env.downloads_dir", "type": "text", "nullable": true, "label": "Agent files folder", "placeholder": "System Downloads folder", "hint": "Each agent saves its files in its own folder in here." },
      { "key": "env.recordings_dir", "type": "text", "nullable": true, "label": "Recordings folder", "placeholder": "Agent files folder", "hint": "Where recordings go when an agent does not name a full path." },
      { "key": "env.max_download_mb", "type": "number", "label": "Hold agent downloads above", "min": 1, "max": 100000, "unit": "MB", "hint": "Larger files wait until you agree to keep them." },
      {
        "key": "env.watch_commands",
        "type": "list",
        "shape": "map",
        "label": "Commands watchers may run",
        "hint": "A watcher can start one of these programs by its name when a page changes.",
        "add": "Add command",
        "columns": [
          { "name": "name", "label": "Command name", "kind": "text", "pattern": "^[A-Za-z0-9_-]+$", "error": "Use letters, digits, - and _ in the name" },
          { "name": "command", "label": "Program and arguments", "kind": "words", "error": "Enter a program to run" }
        ]
      }
    ]
  },
  {
    "id": "backups",
    "title": "Backups",
    "fields": [
      { "key": "backup.auto", "type": "toggle", "label": "Back up automatically", "hint": "Runs in the background while orbweave is open." },
      { "key": "backup.interval_hours", "type": "number", "label": "Every", "min": 1, "max": 720, "unit": "hours", "hint": "Time between two automatic backups." },
      { "key": "backup.target", "type": "target", "label": "Destination", "hint": "Where backups are written." },
      { "key": "backup.keep", "type": "number", "label": "Keep", "min": 1, "max": 100, "unit": "backups", "hint": "Older backups are deleted after each new one." },
      { "key": "backup.include_sessions", "type": "toggle", "label": "Include logins and cookies", "hint": "Restoring then keeps you signed in. These backups are always encrypted." },
      { "key": "backup.include_history", "type": "toggle", "label": "Include history", "hint": "Back up the pages you visited." },
      { "key": "backup.encrypt", "type": "toggle", "label": "Encrypt backups", "hint": "Backups that hold logins, and backups on GitHub, are encrypted even when this is off." },
      { "key": "backup.sync_settings", "type": "toggle", "label": "Sync settings", "hint": "Share settings, Spaces, pinned tabs, favorites, search engines, Boosts and shortcuts between machines that use the same destination." },
      { "key": "backup.last_backup_ms", "type": "time", "label": "Last backup", "hint": "When a backup last finished." }
    ]
  },
  {
    "id": "updates",
    "title": "Updates",
    "fields": []
  }
];
