globalThis.OrbSettingsFields = [
  {
    "id": "general",
    "title": "General",
    "icon": "gear",
    "fields": [
      { "key": "general.restore_session", "group": "Startup", "type": "toggle", "label": "Restore tabs on launch", "default": true, "words": "reopen previous session startup launch continue where left off", "hint": "When off, tabs under Today move to the archive at launch. Pinned tabs always stay." },
      { "key": "general.new_tab_url", "group": "Startup", "type": "text", "label": "New tab page", "default": "", "words": "homepage home page startup start page blank", "placeholder": "Start page", "hint": "Opens in a new window, quick window, split pane or private Space, and at launch when there is no tab to restore. Leave empty for the start page." },
      { "key": "general.default_search", "group": "Search", "type": "engine", "label": "Search engine", "default": "ddg", "words": "google duckduckgo bing default provider omnibox", "hint": "Used by the command bar for plain text." },
      { "key": "general.auto_peek", "group": "Links and menus", "type": "toggle", "label": "Open links from pinned tabs in peek", "default": true, "words": "preview popup overlay", "hint": "Links to other sites open over the pinned tab." },
      { "key": "general.system_context_menu", "group": "Links and menus", "type": "toggle", "label": "Use the system right-click menu", "default": false, "words": "context menu secondary click", "hint": "Show the web engine menu instead of the orbweave menu. Shift and right-click always shows it." },
      { "key": "general.ask_where_to_save", "group": "Downloads", "type": "toggle", "label": "Ask where to save downloads", "default": false, "words": "download location prompt save as", "hint": "Choose a place for every file you download or save as PDF. Agents are never asked." },
      { "key": "general.downloads_dir", "group": "Downloads", "type": "folder", "label": "Downloads folder", "default": null, "words": "download location directory path save", "placeholder": "System Downloads folder", "hint": "Where your downloads and saved pages go." },
      { "key": "general.spell_check", "group": "Language", "type": "toggle", "label": "Check spelling as you type", "default": true, "words": "spellcheck dictionary typos grammar", "hint": "Underline misspelled words in text fields. On Windows a change applies when a page next loads." },
      { "key": "general.translate_to", "group": "Language", "type": "text", "label": "Translate pages to", "default": "", "words": "translation language locale", "placeholder": "System language", "hint": "Language code such as en or pt-BR. Leave empty to use your system language. Pages are translated on this computer." },
      { "key": "general.user_agent", "group": "Advanced", "type": "text", "nullable": true, "label": "User agent", "default": null, "words": "ua string identity compatibility", "placeholder": "Web engine default", "hint": "How the browser names itself to sites. Applies to tabs opened or woken after the change." }
    ]
  },
  {
    "id": "appearance",
    "title": "Appearance",
    "icon": "palette",
    "fields": [
      { "key": "appearance.mode", "group": "Look", "type": "select", "label": "Light or dark", "default": "system", "words": "dark mode night light theme color scheme colour", "options": [{"value": "system", "label": "Match system"}, {"value": "light", "label": "Light"}, {"value": "dark", "label": "Dark"}], "hint": "Colors of orbweave and of sites that support both." },
      { "key": "appearance.motion", "group": "Look", "type": "select", "label": "Animations", "default": "system", "words": "motion transitions effects accessibility", "options": [{"value": "system", "label": "Match system"}, {"value": "full", "label": "Full"}, {"value": "reduced", "label": "Reduced"}, {"value": "off", "label": "Off"}], "hint": "Reduced keeps fades and drops movement; off removes every animation." },
      { "key": "appearance.page_frame", "group": "Look", "type": "toggle", "label": "Frame the page", "default": true, "words": "border margin card edge", "hint": "Show the page as a card, with a thin edge in the color of the Space around it." },
      { "key": "appearance.sidebar_side", "group": "Sidebar", "type": "select", "label": "Sidebar position", "default": "left", "words": "left right vertical tabs tab bar", "options": [{"value": "left", "label": "Left"}, {"value": "right", "label": "Right"}], "hint": "The side of the window that holds your tabs." },
      { "key": "appearance.sidebar_width", "group": "Sidebar", "type": "number", "label": "Sidebar width", "default": 260, "words": "size resize tab bar", "min": 200, "max": 400, "unit": "px", "hint": "You can also drag the edge of the sidebar." },
      { "key": "appearance.sidebar_hidden", "group": "Sidebar", "type": "toggle", "label": "Hide sidebar", "default": false, "words": "compact fullscreen collapse tab bar", "hint": "Show it again with the sidebar shortcut." },
      { "key": "appearance.show_url_bar", "group": "Sidebar", "type": "toggle", "label": "Show address in sidebar", "default": true, "words": "url bar location bar omnibox", "hint": "The address of the current tab, above your tabs." }
    ]
  },
  {
    "id": "tabs",
    "title": "Tabs",
    "icon": "tabs",
    "fields": [
      { "key": "tabs.sleep_enabled", "group": "Sleep", "type": "toggle", "label": "Put inactive tabs to sleep", "default": true, "words": "suspend discard memory saver ram performance battery hibernate", "hint": "A sleeping tab frees its memory and loads again when you open it." },
      { "key": "tabs.sleep_after_minutes", "needs": "tabs.sleep_enabled", "group": "Sleep", "type": "number", "label": "Sleep after", "default": 15, "words": "suspend discard memory saver timeout idle", "min": 1, "max": 720, "unit": "min", "hint": "How long a tab stays hidden before it sleeps." },
      { "key": "tabs.max_awake_tabs", "group": "Sleep", "type": "number", "label": "Most awake tabs", "default": 10, "words": "limit memory saver ram performance", "min": 1, "max": 100, "hint": "Above this, the tab hidden longest sleeps first." },
      { "key": "tabs.never_sleep_audible", "group": "Sleep", "type": "toggle", "label": "Keep tabs playing audio awake", "default": true, "words": "sound music video suspend", "hint": "Music and calls keep playing in hidden tabs." },
      { "key": "tabs.never_sleep_pinned", "group": "Sleep", "type": "toggle", "label": "Keep pinned tabs awake", "default": false, "words": "suspend memory", "hint": "Pinned tabs stay loaded and use more memory." },
      { "key": "tabs.archive_enabled", "group": "Archive", "type": "toggle", "label": "Archive idle Today tabs", "default": true, "words": "auto close old tabs clean up", "hint": "Tabs under Today that you stopped using leave the sidebar. Find them again in the Library." },
      { "key": "tabs.archive_after_hours", "needs": "tabs.archive_enabled", "group": "Archive", "type": "select", "label": "Archive after", "default": 12, "words": "auto close old tabs timeout", "options": [{"value": 12, "label": "12 hours"}, {"value": 24, "label": "24 hours"}, {"value": 168, "label": "7 days"}, {"value": 720, "label": "30 days"}], "hint": "How long a Today tab stays unused before it is archived." },
      { "key": "tabs.archive_keep_days", "needs": "tabs.archive_enabled", "group": "Archive", "type": "number", "label": "Keep archive for", "default": 30, "words": "delete old tabs retention", "min": 1, "max": 365, "unit": "days", "hint": "Older archived tabs are deleted." },
      { "key": "tabs.lazy_restore", "group": "Launch", "type": "toggle", "label": "Load restored tabs when opened", "default": true, "words": "startup launch memory performance", "hint": "When off, tabs of the current Space load at launch, up to the most awake tabs." }
    ]
  },
  {
    "id": "search",
    "title": "Search engines",
    "icon": "search",
    "fields": [
      { "key": "search_engines", "type": "panel", "label": "Search engines", "words": "google duckduckgo bing keyword provider", "hint": "Type a keyword and a space in the command bar to search with that engine." }
    ]
  },
  {
    "id": "shortcuts",
    "title": "Shortcuts",
    "icon": "keyboard",
    "fields": [
      { "key": "general.shortcuts", "type": "panel", "label": "Keyboard shortcuts", "words": "hotkeys keybindings key bindings", "hint": "Type new keys for a command, or clear them to remove the shortcut." }
    ]
  },
  {
    "id": "boosts",
    "title": "Boosts",
    "icon": "bolt",
    "fields": [
      { "key": "boosts", "type": "panel", "label": "Boosts", "words": "custom css javascript userscript extension style theme", "hint": "A Boost changes how one site looks with your own CSS or JavaScript." }
    ]
  },
  {
    "id": "privacy",
    "title": "Privacy",
    "icon": "shield",
    "gap": true,
    "fields": [
      { "key": "privacy.block_trackers", "group": "Shields", "type": "toggle", "label": "Block trackers and ads", "default": true, "words": "adblock ad blocker advertising tracking protection", "hint": "Shields stop them on every tab, using the block lists below." },
      { "key": "privacy.block_cookie_notices", "group": "Shields", "type": "toggle", "label": "Block cookie notices", "default": false, "words": "cookies consent banner popup gdpr", "hint": "Hide cookie banners with the EasyList Cookie List. A few sites need an answer to work: put Shields down there." },
      { "key": "privacy.cosmetic_filtering", "needs": "privacy.block_trackers", "group": "Shields", "type": "toggle", "label": "Hide ad placeholders", "default": true, "words": "adblock empty space element hiding", "hint": "Hide the empty boxes left where ads were blocked." },
      {
        "key": "privacy.shields_off",
        "group": "Shields",
        "type": "list",
        "shape": "strings",
        "label": "Sites without Shields",
        "default": [],
        "words": "adblock whitelist allowlist exceptions allow ads",
        "hint": "Ads, trackers and cookie notices are allowed on these sites.",
        "add": "Add site",
        "columns": [
          { "name": "site", "label": "Site without Shields", "kind": "site", "placeholder": "example.com", "error": "Enter a site such as example.com" }
        ]
      },
      {
        "key": "privacy.filter_lists",
        "group": "Block lists",
        "type": "list",
        "shape": "records",
        "label": "Filter lists",
        "default": [{"enabled": true, "name": "easylist", "url": "https:\/\/easylist.to/easylist/easylist.txt"}, {"enabled": true, "name": "easyprivacy", "url": "https:\/\/easylist.to/easylist/easyprivacy.txt"}],
        "words": "adblock blocklist easylist rules subscriptions",
        "hint": "Lists of ads and trackers that Shields blocks.",
        "add": "Add list",
        "switch": "enabled",
        "columns": [
          { "name": "name", "label": "List name", "kind": "text", "pattern": "^[A-Za-z0-9_-]{1,40}$", "error": "Use letters, digits, - and _ in the name" },
          { "name": "url", "label": "List address", "kind": "text", "pattern": "^https:/{2}\\S+$", "error": "Use an address that starts with https" }
        ]
      },
      { "key": "privacy.filter_update_hours", "group": "Block lists", "type": "number", "label": "Update filter lists every", "default": 24, "words": "adblock blocklist refresh", "min": 1, "max": 720, "unit": "hours", "hint": "Lists older than this are downloaded again." },
      { "key": "privacy.block_third_party_cookies", "group": "Tracking", "type": "toggle", "label": "Block third-party cookies", "default": true, "words": "cross-site tracking", "hint": "Stop sites embedded in a page from tracking you with cookies.", "on": ["linux", "windows"], "notes": {"macos": "Always on in macOS.", "windows": "On Windows, a change fully applies after a restart."} },
      { "key": "privacy.fingerprint_protection", "group": "Tracking", "type": "toggle", "label": "Block fingerprinting", "default": true, "words": "canvas anti-tracking identity", "hint": "Give each site slightly different canvas, WebGL and audio readouts so they cannot track you across sites." },
      { "key": "privacy.clean_links", "group": "Tracking", "type": "toggle", "label": "Remove tracking from links", "default": true, "words": "url parameters utm", "hint": "Strip click IDs such as utm_ and fbclid, and skip known tracking redirects." },
      { "key": "privacy.trim_referrer", "group": "Tracking", "type": "toggle", "label": "Trim the referrer", "default": true, "words": "referer header", "hint": "Tell other sites which site you came from, never the full address." },
      { "key": "privacy.separate_caches", "group": "Tracking", "type": "toggle", "label": "Keep other sites out of the cache", "default": false, "words": "partition isolation cookies storage", "hint": "Sites embedded in pages cannot recognise you by files they stored. Pages load slower, since those files are downloaded every time.", "on": ["linux"] },
      { "key": "privacy.global_privacy_control", "group": "Tracking", "type": "toggle", "label": "Send Global Privacy Control", "default": true, "words": "gpc do not track dnt", "hint": "Tell sites not to sell or share your data." },
      { "key": "privacy.safe_browsing", "group": "Security", "type": "toggle", "label": "Warn about dangerous sites", "default": true, "words": "phishing malware security protection", "hint": "Show a warning before a reported phishing or malware site opens." },
      { "key": "privacy.https_upgrade", "group": "Security", "type": "toggle", "label": "Upgrade to HTTPS", "default": true, "words": "https-only ssl tls secure connection encryption", "hint": "Open sites over HTTPS when they support it, and over HTTP when they do not." },
      { "key": "privacy.webrtc", "group": "Security", "type": "select", "label": "WebRTC addresses", "default": "default", "words": "ip leak vpn calls", "options": [{"value": "default", "label": "Engine default"}, {"value": "proxied_only", "label": "Relays only"}], "hint": "Make calls go through a relay server so a site cannot read your network addresses. Calls on sites without a relay stop working. Applies when a page next loads.", "on": ["macos", "windows"], "notes": {"linux": "Not needed on Linux: pages there have no WebRTC."} },
      { "key": "privacy.autoplay", "group": "Media", "type": "select", "label": "Autoplay", "default": "block_audible", "words": "video sound audio play automatically mute", "options": [{"value": "allow", "label": "Allow"}, {"value": "block_audible", "label": "Block sound"}, {"value": "block", "label": "Block all"}], "hint": "What media may start before you click. Applies when a page next loads, on macOS in tabs opened or woken after the change. On Windows, Allow applies after a restart." },
      { "key": "privacy.record_history", "group": "History and site data", "type": "toggle", "label": "Record history", "default": true, "words": "private incognito browsing data", "hint": "Remember the pages you visit so you can search them." },
      { "key": "privacy.clear_history_on_exit", "needs": "privacy.record_history", "group": "History and site data", "type": "toggle", "label": "Clear history on quit", "default": false, "words": "delete browsing data close incognito", "hint": "Delete every visit in every Space each time orbweave quits." },
      {
        "key": "privacy.forget_on_close",
        "group": "History and site data",
        "type": "list",
        "shape": "strings",
        "label": "Sites to forget when closed",
        "default": [],
        "words": "cookies delete clear site data log out sign out",
        "hint": "When the last tab of a site in a Space closes, its cookies and storage in that Space are removed.",
        "add": "Add site",
        "columns": [
          { "name": "site", "label": "Site to forget", "kind": "site", "placeholder": "example.com", "error": "Enter a site such as example.com" }
        ]
      }
    ]
  },
  {
    "id": "passwords",
    "title": "Passwords",
    "icon": "key",
    "fields": [
      { "key": "page.save_passwords", "group": "Saving and filling", "type": "toggle", "label": "Offer to save passwords", "default": true, "words": "password manager login credentials remember", "hint": "Ask after you sign in to a site with a login that is not saved." },
      { "key": "page.autofill_passwords", "group": "Saving and filling", "type": "toggle", "label": "Fill saved passwords", "default": true, "words": "password manager login credentials autofill sign in", "hint": "Offer your saved logins on sign-in pages." },
      {
        "key": "page.never_save",
        "group": "Saving and filling",
        "type": "list",
        "shape": "strings",
        "label": "Sites that are never saved",
        "default": [],
        "words": "password manager exceptions login credentials",
        "hint": "orbweave does not offer to save a password on these sites.",
        "add": "Add site",
        "columns": [
          { "name": "site", "label": "Site that is never saved", "kind": "origin", "placeholder": "example.com", "error": "Enter a site such as example.com" }
        ]
      },
      { "key": "page.vault", "type": "panel", "label": "Saved logins", "words": "password manager passkeys credentials import export", "hint": "Show, copy or remove the logins you saved." }
    ]
  },
  {
    "id": "autofill",
    "title": "Addresses and cards",
    "icon": "card",
    "fields": [
      { "key": "page.autofill_addresses", "group": "Filling", "type": "toggle", "label": "Fill saved addresses", "default": true, "words": "autofill form name phone email", "hint": "Offer your addresses in forms that ask for one." },
      { "key": "page.autofill_cards", "group": "Filling", "type": "toggle", "label": "Fill saved cards", "default": true, "words": "autofill payment credit debit", "hint": "Offer your cards on secure payment pages. You always type the security code." },
      { "key": "page.profiles", "type": "panel", "label": "Saved addresses", "words": "autofill form name phone email", "hint": "Used to fill forms, by you and by agents." },
      { "key": "page.cards", "type": "panel", "label": "Saved cards", "words": "payment credit debit autofill", "hint": "Kept in the system keychain. When you edit a card, leave its number empty to keep it." }
    ]
  },
  {
    "id": "agents",
    "title": "Agents",
    "icon": "agent",
    "gap": true,
    "fields": [
      { "key": "agents.enabled", "group": "Access", "type": "toggle", "label": "Allow agents", "default": true, "words": "ai mcp automation bot", "hint": "Agents connect through the CLI, MCP or HTTP." },
      { "key": "agents.default_access", "group": "Access", "type": "select", "label": "Default access", "default": "full", "words": "ai permission automation", "options": [{"value": "full", "label": "Full"}, {"value": "read_only", "label": "Read only"}, {"value": "off", "label": "Off"}], "hint": "What agents may do in a Space without its own choice." },
      { "key": "agents.confirm_sensitive", "group": "Access", "type": "toggle", "label": "Ask before sensitive actions", "default": true, "words": "ai approval permission safety", "hint": "You approve steps such as changing settings, deleting data or reading cookies." },
      {
        "key": "agents.space_confirm",
        "group": "Access",
        "type": "list",
        "shape": "map",
        "label": "Approval per Space",
        "default": {},
        "words": "ai permission exceptions",
        "hint": "Overrides the choice above in one Space or in every Space.",
        "add": "Add rule",
        "columns": [
          { "name": "space", "label": "Space for the approval rule", "kind": "space", "every": true, "error": "Pick a Space" },
          { "name": "level", "label": "When to ask", "kind": "select", "options": [{"value": "sensitive", "label": "Sensitive actions"}, {"value": "always", "label": "Always"}, {"value": "never", "label": "Never"}], "error": "Pick when to ask" }
        ]
      },
      { "key": "agents.show_activity", "group": "While agents work", "type": "toggle", "label": "Show agent activity", "default": true, "words": "ai status", "hint": "Show which agents work and what they do in the sidebar." },
      { "key": "agents.background_tabs", "group": "While agents work", "type": "toggle", "label": "Run agent tabs in the background", "default": true, "words": "ai hidden", "hint": "When off, agents open tabs in front of you." },
      { "key": "page.max_parallel", "group": "While agents work", "type": "number", "label": "Most tabs at once", "default": 16, "words": "ai limit concurrency", "min": 1, "max": 16, "unit": "tabs", "hint": "How many tabs one agent call may work in at the same time." },
      { "key": "env.block_agent_ads", "group": "While agents work", "type": "toggle", "label": "Block ads in agent tabs", "default": true, "words": "ai adblock ad blocker", "hint": "Block ads and trackers for agents even when Shields are off." },
      {
        "key": "env.cookie_value_spaces",
        "group": "What agents can reach",
        "type": "list",
        "shape": "strings",
        "label": "Spaces with readable cookies",
        "default": [],
        "words": "ai cookies session login",
        "hint": "Agents can read cookie values, which include your logins, in these Spaces.",
        "add": "Add Space",
        "columns": [
          { "name": "space", "label": "Space with readable cookies", "kind": "space", "error": "Pick a Space" }
        ]
      },
      { "key": "page.page_world_eval", "group": "What agents can reach", "type": "toggle", "label": "Let agents run scripts as the page", "default": false, "words": "ai javascript eval", "hint": "Agent scripts can then read and change the page's own JavaScript." },
      {
        "key": "page.upload_roots",
        "group": "What agents can reach",
        "type": "list",
        "shape": "strings",
        "label": "Folders agents may upload from",
        "default": [],
        "words": "ai files directory path",
        "hint": "When the list is empty, agents may upload any file you can read.",
        "add": "Add folder",
        "choose": true,
        "columns": [
          { "name": "folder", "label": "Upload folder", "kind": "text" }
        ]
      },
      {
        "key": "env.watch_commands",
        "group": "What agents can reach",
        "type": "list",
        "shape": "map",
        "label": "Commands watchers may run",
        "default": {},
        "words": "ai monitor program notification",
        "hint": "A watcher can start one of these programs by its name when a page changes.",
        "add": "Add command",
        "columns": [
          { "name": "name", "label": "Command name", "kind": "text", "pattern": "^[A-Za-z0-9_-]+$", "error": "Use letters, digits, - and _ in the name" },
          { "name": "command", "label": "Program and arguments", "kind": "words", "error": "Enter a program to run" }
        ]
      },
      { "key": "env.downloads_dir", "group": "Files", "type": "folder", "label": "Agent files folder", "default": null, "words": "ai download location directory path", "placeholder": "System Downloads folder", "hint": "Each agent saves its files in its own folder in here." },
      { "key": "env.recordings_dir", "group": "Files", "type": "folder", "label": "Recordings folder", "default": null, "words": "video screen capture directory path", "placeholder": "Agent files folder", "hint": "Where recordings go when an agent does not name a full path." },
      { "key": "env.max_download_mb", "group": "Files", "type": "number", "label": "Hold agent downloads above", "default": 500, "words": "size limit", "min": 1, "max": 100000, "unit": "MB", "hint": "Larger files wait until you agree to keep them." },
      { "key": "agents.port", "group": "Connection", "type": "number", "label": "HTTP port", "default": 0, "words": "server mcp network localhost", "min": 0, "max": 65535, "hint": "0 picks a free port. The HTTP server moves to a new port at once." }
    ]
  },
  {
    "id": "backups",
    "title": "Backups",
    "icon": "cloud",
    "gap": true,
    "fields": [
      { "key": "backup.auto", "group": "Schedule", "type": "toggle", "label": "Back up automatically", "default": false, "words": "schedule save copy", "hint": "Runs in the background while orbweave is open." },
      { "key": "backup.interval_hours", "needs": "backup.auto", "group": "Schedule", "type": "number", "label": "Every", "default": 24, "words": "frequency schedule how often", "min": 1, "max": 720, "unit": "hours", "hint": "Time between two automatic backups." },
      { "key": "backup.keep", "group": "Schedule", "type": "number", "label": "Keep", "default": 10, "words": "retention number copies", "min": 1, "max": 100, "unit": "backups", "hint": "Older backups are deleted after each new one." },
      { "key": "backup.last_backup_ms", "group": "Schedule", "type": "time", "label": "Last backup", "words": "date status", "hint": "When a backup last finished." },
      { "key": "backup.include_sessions", "group": "What to back up", "type": "toggle", "label": "Include logins and cookies", "default": true, "words": "password sign in", "hint": "Restoring then keeps you signed in. These backups are always encrypted." },
      { "key": "backup.include_history", "group": "What to back up", "type": "toggle", "label": "Include history", "default": true, "words": "browsing data", "hint": "Back up the pages you visited." },
      { "key": "backup.encrypt", "group": "What to back up", "type": "toggle", "label": "Encrypt backups", "default": true, "words": "security password protection", "hint": "Backups that hold logins, and backups on GitHub, are encrypted even when this is off." },
      { "key": "backup.target", "group": "Destination and sync", "type": "target", "label": "Destination", "default": {"kind": "local"}, "words": "location cloud icloud dropbox google drive onedrive folder path", "hint": "Where backups are written." },
      { "key": "backup.sync_settings", "group": "Destination and sync", "type": "toggle", "label": "Sync settings", "default": false, "words": "synchronize devices account", "hint": "Share settings, Spaces, pinned tabs, favorites, search engines, Boosts and shortcuts between machines that use the same destination." }
    ]
  },
  {
    "id": "updates",
    "title": "Updates",
    "icon": "download",
    "fields": []
  }
];
