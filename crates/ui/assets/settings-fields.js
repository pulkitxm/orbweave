globalThis.OrbSettingsFields = [
  {
    "id": "general",
    "title": "General",
    "icon": "gear",
    "fields": [
      { "key": "general.restore_session", "group": "Startup", "type": "toggle", "label": "Restore tabs on launch", "default": true, "words": "continue where you left off reopen windows tabs from last time previous session on startup launch", "hint": "When off, tabs under Today move to the archive at launch. Pinned tabs always stay." },
      { "key": "tabs.lazy_restore", "group": "Startup", "type": "toggle", "label": "Load restored tabs when opened", "default": true, "words": "startup launch memory performance slow start", "hint": "When off, tabs of the current Space load at launch, up to the maximum of awake tabs." },
      { "key": "general.new_tab_url", "group": "Startup", "type": "text", "label": "Home page", "default": "", "words": "homepage new tab page start page startup on startup open specific page blank new window", "placeholder": "Start page", "hint": "Opens in new windows, split panes and private Spaces. Leave it empty for the start page." },
      { "key": "general.ask_where_to_save", "group": "Downloads", "type": "toggle", "label": "Ask where to save downloads", "default": false, "words": "ask where to save each file before downloading download location prompt save as", "hint": "Choose a place for every file you download or save as PDF. Agents are never asked." },
      { "key": "general.downloads_dir", "group": "Downloads", "type": "folder", "label": "Downloads folder", "default": null, "words": "download location where downloads go save files to directory path change", "placeholder": "System Downloads folder", "hint": "Where your downloads and saved pages go." },
      { "key": "general.auto_peek", "group": "Links and menus", "type": "toggle", "label": "Open links from pinned tabs in peek", "default": true, "words": "preview popup overlay little arc glance", "hint": "Peek shows a link to another site in a panel over the pinned tab." },
      { "key": "general.system_context_menu", "group": "Links and menus", "type": "toggle", "label": "Use the system right-click menu", "default": false, "words": "context menu secondary click", "hint": "Replaces the orbweave menu. Shift and right-click shows the system menu either way." },
      { "key": "general.spell_check", "group": "Language", "type": "toggle", "label": "Check spelling as you type", "default": true, "words": "spell check spellcheck checker dictionary typos grammar autocorrect", "hint": "Underline misspelled words in text fields.", "notes": {"windows": "On Windows a change applies when a page next loads."} },
      { "key": "general.translate_to", "group": "Language", "type": "text", "label": "Translate pages to", "default": "", "words": "google translate translation preferred language locale", "placeholder": "System language", "hint": "A language code such as en or pt-BR. Pages are translated on this computer." },
      { "key": "general.user_agent", "group": "Advanced", "type": "text", "nullable": true, "label": "User agent", "default": null, "words": "ua string identity compatibility", "placeholder": "Web engine default", "hint": "How the browser names itself to sites. Applies to tabs opened or woken after the change." }
    ]
  },
  {
    "id": "appearance",
    "title": "Appearance",
    "icon": "palette",
    "fields": [
      { "key": "appearance.mode", "group": "Look", "type": "select", "label": "Light or dark", "default": "system", "words": "dark mode dark theme night light theme color scheme colour", "options": [{"value": "system", "label": "Match system"}, {"value": "light", "label": "Light"}, {"value": "dark", "label": "Dark"}], "hint": "Colors of orbweave and of sites that support both." },
      { "key": "appearance.motion", "group": "Look", "type": "select", "label": "Animations", "default": "system", "words": "reduce motion transitions effects accessibility", "options": [{"value": "system", "label": "Match system"}, {"value": "full", "label": "Full"}, {"value": "reduced", "label": "Reduced"}, {"value": "off", "label": "Off"}], "hint": "Reduced keeps fades and drops movement. Off removes every animation." },
      { "key": "appearance.page_frame", "group": "Look", "type": "toggle", "label": "Frame the page", "default": true, "words": "border margin card edge rounded corners", "hint": "Show the page as a card, with an edge in the color of the Space around it." },
      { "key": "appearance.sidebar_side", "group": "Sidebar", "type": "select", "label": "Sidebar position", "default": "left", "words": "left right vertical tabs tab bar strip side", "options": [{"value": "left", "label": "Left"}, {"value": "right", "label": "Right"}], "hint": "The side of the window that holds your tabs." },
      { "key": "appearance.sidebar_width", "group": "Sidebar", "type": "number", "label": "Sidebar width", "default": 260, "words": "size resize tab bar wider", "min": 200, "max": 400, "unit": "px", "hint": "You can also drag the edge of the sidebar." },
      { "key": "appearance.sidebar_hidden", "group": "Sidebar", "type": "toggle", "label": "Hide sidebar", "default": false, "words": "compact mode fullscreen collapse tab bar vertical tabs", "hint": "Rest the mouse on the window edge, or use the sidebar shortcut, to see it again." },
      { "key": "appearance.show_url_bar", "group": "Sidebar", "type": "toggle", "label": "Show address in sidebar", "default": true, "words": "url address bar location bar toolbar omnibox", "hint": "The address of the current tab, above your tabs." }
    ]
  },
  {
    "id": "tabs",
    "title": "Tabs",
    "icon": "tabs",
    "fields": [
      { "key": "tabs.sleep_enabled", "group": "Sleep", "type": "toggle", "label": "Put inactive tabs to sleep", "default": true, "words": "memory saver suspend discard ram performance battery hibernate unload", "hint": "A sleeping tab frees its memory and loads again when you open it." },
      { "key": "tabs.sleep_after_minutes", "needs": "tabs.sleep_enabled", "group": "Sleep", "type": "number", "label": "Sleep after", "default": 15, "words": "suspend discard memory saver timeout idle", "min": 1, "max": 720, "unit": "min", "hint": "How long a tab stays hidden before it sleeps." },
      { "key": "tabs.max_awake_tabs", "group": "Sleep", "type": "number", "label": "Maximum awake tabs", "default": 10, "words": "limit most memory saver ram performance", "min": 1, "max": 100, "unit": "tabs", "hint": "When more are awake, the tab hidden longest sleeps first." },
      { "key": "tabs.never_sleep_audible", "group": "Sleep", "type": "toggle", "label": "Keep tabs playing audio awake", "default": true, "words": "sound music video suspend", "hint": "Music and calls keep playing in hidden tabs." },
      { "key": "tabs.never_sleep_pinned", "group": "Sleep", "type": "toggle", "label": "Keep pinned tabs awake", "default": false, "words": "suspend memory always keep these sites active", "hint": "Pinned tabs stay loaded and use more memory." },
      { "key": "tabs.archive_enabled", "group": "Archive", "type": "toggle", "label": "Archive unused tabs", "default": true, "words": "auto archive today tabs auto close old inactive tabs clean up", "hint": "Tabs under Today that you stopped using move to the Library." },
      { "key": "tabs.archive_after_hours", "needs": "tabs.archive_enabled", "group": "Archive", "type": "select", "label": "Archive after", "default": 12, "words": "auto archive tabs after auto close old tabs timeout", "options": [{"value": 12, "label": "12 hours"}, {"value": 24, "label": "24 hours"}, {"value": 168, "label": "7 days"}, {"value": 720, "label": "30 days"}], "hint": "How long a tab under Today stays unused before it is archived." },
      { "key": "tabs.archive_keep_days", "needs": "tabs.archive_enabled", "group": "Archive", "type": "number", "label": "Keep archived tabs for", "default": 30, "words": "delete old tabs archive retention", "min": 1, "max": 365, "unit": "days", "hint": "Older archived tabs are deleted." }
    ]
  },
  {
    "id": "search",
    "title": "Search engines",
    "icon": "search",
    "fields": [
      { "key": "general.default_search", "group": "Default", "type": "engine", "label": "Default search engine", "default": "ddg", "words": "google duckduckgo bing provider used in the address bar omnibox", "hint": "Searches what you type in the command bar when it is not an address." },
      { "key": "search_engines", "type": "panel", "label": "All search engines", "words": "google duckduckgo bing keyword provider site search manage add", "hint": "Type a keyword and a space in the command bar to search with that engine." }
    ]
  },
  {
    "id": "shortcuts",
    "title": "Shortcuts",
    "icon": "keyboard",
    "fields": [
      { "key": "general.shortcuts", "type": "panel", "label": "Keyboard shortcuts", "words": "hotkeys keybindings key bindings change keys", "hint": "Type new keys for a command, or clear them to remove the shortcut." }
    ]
  },
  {
    "id": "boosts",
    "title": "Boosts",
    "icon": "bolt",
    "fields": [
      { "key": "boosts", "type": "panel", "label": "Boosts", "words": "extensions add-ons plugins userscripts custom css javascript style sites", "hint": "A Boost changes how one site looks or works with your own CSS or JavaScript." }
    ]
  },
  {
    "id": "shields",
    "title": "Ad blocking",
    "icon": "shield",
    "gap": true,
    "hint": "Shields block ads and trackers. Open pages follow when you reload them.",
    "fields": [
      { "key": "privacy.block_trackers", "group": "Shields", "type": "toggle", "label": "Block trackers and ads", "default": true, "words": "ad blocker adblock ad block advertising tracking protection shields", "hint": "Stop them on every site, using the filter lists." },
      { "key": "privacy.cosmetic_filtering", "needs": "privacy.block_trackers", "group": "Shields", "type": "toggle", "label": "Hide ad placeholders", "default": true, "words": "adblock empty space element hiding", "hint": "Hide the empty boxes left where ads were blocked." },
      { "key": "privacy.block_cookie_notices", "group": "Shields", "type": "toggle", "label": "Block cookie notices", "default": false, "words": "cookie banners cookies consent popup pop-ups gdpr accept", "hint": "Hide cookie banners. If a site then stops working, add it to the sites where ads are allowed." },
      {
        "key": "privacy.shields_off",
        "group": "Shields",
        "type": "list",
        "shape": "strings",
        "label": "Sites where ads are allowed",
        "default": [],
        "words": "adblock whitelist allowlist exceptions shields down turn off ad blocker for this one site block ads",
        "hint": "Shields are down on these sites. The shield in the address does the same for the open site.",
        "add": "Add site",
        "columns": [
          { "name": "site", "label": "Site where ads are allowed", "kind": "site", "placeholder": "example.com", "error": "Enter a site such as example.com" }
        ]
      },
      {
        "key": "privacy.filter_lists",
        "group": "Filter lists",
        "type": "list",
        "shape": "records",
        "label": "Filter lists",
        "default": [{"enabled": true, "name": "easylist", "url": "https:\/\/easylist.to/easylist/easylist.txt"}, {"enabled": true, "name": "easyprivacy", "url": "https:\/\/easylist.to/easylist/easyprivacy.txt"}],
        "words": "adblock block lists blocklist easylist ublock rules subscriptions content filters",
        "hint": "Lists of the ads and trackers to block.",
        "add": "Add list",
        "switch": "enabled",
        "columns": [
          { "name": "name", "label": "List name", "kind": "text", "pattern": "^[A-Za-z0-9_-]{1,40}$", "error": "Use letters, digits, - and _ in the name" },
          { "name": "url", "label": "List address", "kind": "text", "pattern": "^https:/{2}\\S+$", "error": "Use an address that starts with https" }
        ]
      },
      { "key": "privacy.filter_update_hours", "group": "Filter lists", "type": "number", "label": "Update filter lists every", "default": 24, "words": "adblock blocklist refresh", "min": 1, "max": 720, "unit": "hours", "hint": "Lists older than this are downloaded again." }
    ]
  },
  {
    "id": "privacy",
    "title": "Privacy and security",
    "icon": "lock",
    "fields": [
      { "key": "privacy.record_history", "group": "History and site data", "type": "toggle", "label": "Record history", "default": true, "words": "save remember browsing history visited pages", "hint": "Remember the pages you visit so you can search them." },
      { "key": "privacy.clear_history_on_exit", "needs": "privacy.record_history", "group": "History and site data", "type": "toggle", "label": "Clear history on quit", "default": false, "words": "delete browsing data when you close all windows exit", "hint": "Delete every visit in every Space each time orbweave quits. The archive keeps closed tabs." },
      {
        "key": "privacy.forget_on_close",
        "group": "History and site data",
        "type": "list",
        "shape": "strings",
        "label": "Sites to forget when closed",
        "default": [],
        "words": "clear cookies delete cookies remove website data clear site data on exit log out sign out",
        "hint": "When the last tab of a site in a Space closes, its cookies and storage there are removed.",
        "add": "Add site",
        "columns": [
          { "name": "site", "label": "Site to forget", "kind": "site", "placeholder": "example.com", "error": "Enter a site such as example.com" }
        ]
      },
      { "key": "privacy.safe_browsing", "group": "Security", "type": "toggle", "label": "Warn about dangerous sites", "default": true, "words": "safe browsing fraudulent website warning phishing malware scam security protection", "hint": "Show a warning before a reported phishing or malware site opens." },
      { "key": "privacy.https_upgrade", "group": "Security", "type": "toggle", "label": "Upgrade to HTTPS", "default": true, "words": "always use secure connections https-only https everywhere ssl tls encryption", "hint": "Open sites over HTTPS when they support it, and over HTTP when they do not." },
      { "key": "privacy.autoplay", "group": "Sites", "type": "select", "label": "Autoplay", "default": "block_audible", "words": "stop videos playing automatically auto-play sound audio media mute", "options": [{"value": "allow", "label": "Allow"}, {"value": "block_audible", "label": "Block sound"}, {"value": "block", "label": "Block all"}], "hint": "What videos and music may start before you click.", "notes": {"macos": "On macOS a change applies to tabs opened or woken after it.", "windows": "On Windows a change applies when a page next loads, and Allow after a restart.", "linux": "On Linux a change applies when a page next loads."} },
      { "key": "privacy.block_third_party_cookies", "group": "Tracking", "type": "toggle", "label": "Block third-party cookies", "default": true, "words": "cross-site tracking prevent", "hint": "Stop sites embedded in a page from tracking you with cookies.", "on": ["linux", "windows"], "notes": {"macos": "Always on in macOS.", "windows": "On Windows a change fully applies after a restart."} },
      { "key": "privacy.fingerprint_protection", "group": "Tracking", "type": "toggle", "label": "Block fingerprinting", "default": true, "words": "fingerprint canvas anti-tracking identity", "hint": "Change canvas, WebGL and audio readouts a little per site, so sites cannot recognise you by them." },
      { "key": "privacy.clean_links", "group": "Tracking", "type": "toggle", "label": "Remove tracking from links", "default": true, "words": "url parameters utm", "hint": "Strip click IDs such as utm_ and fbclid, and skip known tracking redirects." },
      { "key": "privacy.trim_referrer", "group": "Tracking", "type": "toggle", "label": "Trim the referrer", "default": true, "words": "referer header", "hint": "Tell other sites which site you came from, never the full address." },
      { "key": "privacy.global_privacy_control", "group": "Tracking", "type": "toggle", "label": "Send Global Privacy Control", "default": true, "words": "do not track request dnt gpc sell share data", "hint": "Tell sites not to sell or share your data." },
      { "key": "privacy.separate_caches", "group": "Tracking", "type": "toggle", "label": "Keep other sites out of the cache", "default": false, "words": "partition isolation cookies storage", "hint": "Embedded sites cannot recognise you by files they stored. Pages load slower.", "on": ["linux"] },
      { "key": "privacy.webrtc", "group": "Tracking", "type": "select", "label": "WebRTC addresses", "default": "default", "words": "webrtc ip handling policy leak hide ip address vpn calls", "options": [{"value": "default", "label": "Engine default"}, {"value": "proxied_only", "label": "Relays only"}], "hint": "Relays only hides your network addresses from sites. Calls without a relay stop working.", "on": ["macos", "windows"], "notes": {"linux": "Not needed on Linux: pages there have no WebRTC."} }
    ]
  },
  {
    "id": "passwords",
    "title": "Passwords",
    "icon": "key",
    "fields": [
      { "key": "page.save_passwords", "group": "Saving and filling", "type": "toggle", "label": "Offer to save passwords", "default": true, "words": "password manager login credentials remember ask", "hint": "Ask after you sign in to a site with a login that is not saved." },
      { "key": "page.autofill_passwords", "group": "Saving and filling", "type": "toggle", "label": "Fill saved passwords", "default": true, "words": "password manager login credentials autofill sign in automatically", "hint": "Offer your saved logins on sign-in pages." },
      {
        "key": "page.never_save",
        "group": "Saving and filling",
        "type": "list",
        "shape": "strings",
        "label": "Sites that are never saved",
        "default": [],
        "words": "password manager exceptions declined sites login credentials",
        "hint": "orbweave does not offer to save a password on these sites.",
        "add": "Add site",
        "columns": [
          { "name": "site", "label": "Site that is never saved", "kind": "origin", "placeholder": "example.com", "error": "Enter a site such as example.com" }
        ]
      },
      { "key": "page.vault", "type": "panel", "label": "Saved passwords", "words": "password manager view show passwords passkeys logins credentials", "hint": "Show, copy or remove the logins you saved." }
    ]
  },
  {
    "id": "autofill",
    "title": "Addresses and cards",
    "icon": "card",
    "fields": [
      { "key": "page.autofill_addresses", "group": "Filling", "type": "toggle", "label": "Fill saved addresses", "default": true, "words": "autofill address form contact info name phone email", "hint": "Offer your addresses in forms that ask for one." },
      { "key": "page.autofill_cards", "group": "Filling", "type": "toggle", "label": "Fill saved cards", "default": true, "words": "autofill payment methods credit card debit card", "hint": "Offer your cards on secure payment pages. You always type the security code." },
      { "key": "page.profiles", "type": "panel", "label": "Saved addresses", "words": "autofill address form contact info name phone email", "hint": "Used to fill forms, by you and by agents." },
      { "key": "page.cards", "type": "panel", "label": "Saved cards", "words": "payment methods credit card debit card autofill wallet", "hint": "Kept in the system keychain. When you edit a card, leave its number empty to keep it." }
    ]
  },
  {
    "id": "agents",
    "title": "Agents",
    "icon": "agent",
    "gap": true,
    "fields": [
      { "key": "agents.enabled", "group": "Access", "type": "toggle", "label": "Allow agents", "default": true, "words": "ai turn off ai assistant mcp automation bot", "hint": "AI programs can use this browser through the command line, MCP or HTTP." },
      { "key": "agents.default_access", "group": "Access", "type": "select", "label": "Default access", "default": "full", "words": "what agents may do can do ai permission automation", "options": [{"value": "full", "label": "Full"}, {"value": "read_only", "label": "Read only"}, {"value": "off", "label": "Off"}], "hint": "What agents may do in a Space without its own choice." },
      { "key": "agents.confirm_sensitive", "group": "Access", "type": "toggle", "label": "Ask before sensitive actions", "default": true, "words": "ai approval permission safety what agents may do", "hint": "You approve steps such as changing settings, deleting data or reading cookies." },
      {
        "key": "agents.space_confirm",
        "group": "Access",
        "type": "list",
        "shape": "map",
        "label": "Approval per Space",
        "default": {},
        "words": "ai permission exceptions",
        "hint": "When to ask in one Space or in every Space, whatever the switch says.",
        "add": "Add rule",
        "columns": [
          { "name": "space", "label": "Space for the approval rule", "kind": "space", "every": true, "error": "Pick a Space" },
          { "name": "level", "label": "When to ask", "kind": "select", "options": [{"value": "sensitive", "label": "Sensitive actions"}, {"value": "always", "label": "Always"}, {"value": "never", "label": "Never"}], "error": "Pick when to ask" }
        ]
      },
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
      { "key": "agents.show_activity", "group": "While agents work", "type": "toggle", "label": "Show agent activity", "default": true, "words": "ai status", "hint": "Show which agents work and what they do in the sidebar." },
      { "key": "agents.background_tabs", "group": "While agents work", "type": "toggle", "label": "Run agent tabs in the background", "default": true, "words": "ai hidden", "hint": "When off, agents open tabs in front of you." },
      { "key": "page.max_parallel", "group": "While agents work", "type": "number", "label": "Maximum agent tabs at once", "default": 16, "words": "ai limit most concurrency parallel", "min": 1, "max": 16, "unit": "tabs", "hint": "How many tabs one agent call may work in at the same time." },
      { "key": "env.block_agent_ads", "group": "While agents work", "type": "toggle", "label": "Block ads in agent tabs", "default": true, "words": "ai adblock ad blocker", "hint": "Block ads and trackers for agents even when Shields are off." },
      { "key": "env.downloads_dir", "group": "Agent files", "type": "folder", "label": "Agent files folder", "default": null, "words": "ai download location directory path", "placeholder": "System Downloads folder", "hint": "Each agent saves its files in its own folder in here." },
      { "key": "env.recordings_dir", "group": "Agent files", "type": "folder", "label": "Recordings folder", "default": null, "words": "video screen capture directory path", "placeholder": "Agent files folder", "hint": "Where recordings go when an agent does not name a full path." },
      { "key": "env.max_download_mb", "group": "Agent files", "type": "number", "label": "Hold agent downloads above", "default": 500, "words": "size limit", "min": 1, "max": 100000, "unit": "MB", "hint": "Larger files wait until you agree to keep them." },
      { "key": "agents.port", "group": "Connection", "type": "number", "label": "HTTP port", "default": 0, "words": "server mcp network localhost", "min": 0, "max": 65535, "hint": "0 picks a free port. The HTTP server moves to a new port at once." }
    ]
  },
  {
    "id": "backups",
    "title": "Backups",
    "icon": "cloud",
    "gap": true,
    "fields": [
      { "key": "backup.auto", "group": "Schedule", "type": "toggle", "label": "Back up automatically", "default": false, "words": "automatic backup schedule save copy", "hint": "Runs in the background while orbweave is open." },
      { "key": "backup.interval_hours", "needs": "backup.auto", "group": "Schedule", "type": "number", "label": "Back up every", "default": 24, "words": "frequency schedule how often", "min": 1, "max": 720, "unit": "hours", "hint": "Time between two automatic backups." },
      { "key": "backup.keep", "group": "Schedule", "type": "number", "label": "Backups to keep", "default": 10, "words": "retention number copies old", "min": 1, "max": 100, "unit": "backups", "hint": "Older backups are deleted after each new one." },
      { "key": "backup.last_backup_ms", "group": "Schedule", "type": "time", "label": "Last backup", "words": "back up now date status", "hint": "When a backup last finished." },
      { "key": "backup.include_sessions", "group": "What to back up", "type": "toggle", "label": "Include logins and cookies", "default": true, "words": "password sign in", "hint": "Restoring then keeps you signed in. These backups are always encrypted." },
      { "key": "backup.include_history", "group": "What to back up", "type": "toggle", "label": "Include history", "default": true, "words": "browsing data", "hint": "Back up the pages you visited." },
      { "key": "backup.encrypt", "group": "What to back up", "type": "toggle", "label": "Encrypt backups", "default": true, "words": "security password protection", "hint": "Backups that hold logins, and backups on GitHub, are encrypted even when this is off." },
      { "key": "backup.target", "group": "Destination and sync", "type": "target", "label": "Destination", "default": {"kind": "local"}, "words": "backup location where backups go cloud icloud dropbox google drive onedrive github folder path", "hint": "Where backups are written." },
      { "key": "backup.sync_settings", "group": "Destination and sync", "type": "toggle", "label": "Sync settings", "default": false, "words": "synchronize sync my devices computers account sign in", "hint": "Share settings, Spaces, pinned tabs and favorites with your machines that use the same destination." }
    ]
  },
  {
    "id": "updates",
    "title": "Updates",
    "icon": "download",
    "fields": []
  }
];
