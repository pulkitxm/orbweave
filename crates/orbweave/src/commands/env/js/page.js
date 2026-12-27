(function (config) {
  "use strict";
  const channel = String((config && config.channel) || "");
  if (!channel) return;
  const win = window;
  const bus = win.visualViewport;
  const apply = Reflect.apply;
  const dispatch = EventTarget.prototype.dispatchEvent;
  const listen = EventTarget.prototype.addEventListener;
  const NativeCustomEvent = CustomEvent;
  const detailOf = Object.getOwnPropertyDescriptor(CustomEvent.prototype, "detail").get;
  const later = queueMicrotask;
  const refuse = Event.prototype.preventDefault;
  const NativeURL = URL;
  const NativeResponse = win.Response;
  const NativeHeaders = win.Headers;
  const NativePromise = Promise;
  const NativeTypeError = TypeError;
  const stringify = JSON.stringify;
  const parse = JSON.parse;
  const define = Object.defineProperty;
  const clock = Date.now;
  const token = Math.random().toString(36).slice(2) + clock().toString(36);
  const top = win === win.top;
  const state = { bodies: false, maxBody: 65536, types: null, routes: [], latency: 0, offline: false, emulation: null };
  const queue = [];
  let connected = false;
  let sequence = 0;
  const MAX_SHAPE_BYTES = 524288;

  const again = { __proto__: null, cancelable: true, detail: stringify(config.settings || null) };
  if (!apply(dispatch, bus, [new NativeCustomEvent(channel + ":again", again)])) return;
  apply(listen, bus, [
    channel + ":again",
    (event) => {
      const settings = parse(apply(detailOf, event, []));
      apply(refuse, event, []);
      apply(later, win, [() => configure(settings)]);
    },
  ]);

  function send(detail) {
    try {
      apply(dispatch, bus, [new NativeCustomEvent(channel, { __proto__: null, detail })]);
    } catch (error) {
      return;
    }
  }

  function post(record) {
    let detail;
    try {
      detail = stringify({ __proto__: null, ...record, doc: token });
    } catch (error) {
      return;
    }
    if (connected) send(detail);
    else if (queue.length < 1000) queue.push(detail);
  }

  apply(listen, bus, [
    channel + ":control",
    (event) => {
      let message;
      try {
        message = parse(apply(detailOf, event, []));
      } catch (error) {
        return;
      }
      if (message && message.type === "hello" && !connected) {
        connected = true;
        for (const detail of queue.splice(0)) send(detail);
      } else if (message && message.type === "configure") {
        apply(later, win, [() => configure(message.config)]);
      }
    },
    true,
  ]);

  function absolute(raw) {
    try {
      return new NativeURL(String(raw), win.document.baseURI).href;
    } catch (error) {
      return String(raw);
    }
  }

  function glob(pattern, text) {
    let source = "^";
    for (const ch of String(pattern)) {
      if (ch === "*") source += ".*";
      else if (ch === "?") source += ".";
      else source += ch.replace(/[.+^${}()|[\]\\/]/g, "\\$&");
    }
    try {
      return new RegExp(source + "$").test(text);
    } catch (error) {
      return false;
    }
  }

  function routeFor(url, method) {
    for (const route of state.routes) {
      if (route.site && route.site !== String(self.origin)) continue;
      if (route.method && String(route.method).toUpperCase() !== method) continue;
      const pattern = String(route.pattern || "");
      if (pattern.indexOf("*") === -1 && pattern.indexOf("?") === -1 ? url.indexOf(pattern) !== -1 : glob(pattern, url)) return route;
    }
    return null;
  }

  function wanted(type) {
    return !state.types || state.types.indexOf(type) !== -1;
  }

  function headerList(headers) {
    const list = [];
    try {
      if (!headers) return list;
      if (typeof headers.forEach === "function" && !Array.isArray(headers)) headers.forEach((value, name) => list.push([String(name), String(value)]));
      else if (Array.isArray(headers)) for (const pair of headers) list.push([String(pair[0]), String(pair[1])]);
      else for (const name of Object.keys(headers)) list.push([String(name), String(headers[name])]);
    } catch (error) {
      return list;
    }
    return list;
  }

  function rawHeaders(text) {
    const list = [];
    for (const line of String(text || "").split(/\r?\n/)) {
      const at = line.indexOf(":");
      if (at > 0) list.push([line.slice(0, at).trim(), line.slice(at + 1).trim()]);
    }
    return list;
  }

  function bodyText(body) {
    if (body == null) return null;
    if (typeof body === "string") return body;
    try {
      if (body instanceof URLSearchParams) return body.toString();
      if (typeof FormData === "function" && body instanceof FormData) {
        const parts = [];
        body.forEach((value, name) => parts.push(name + "=" + (typeof value === "string" ? value : "[file]")));
        return parts.join("&");
      }
    } catch (error) {
      return "[body]";
    }
    return "[binary]";
  }

  function clip(text) {
    if (text == null) return { text: null, truncated: false };
    const value = String(text);
    if (value.length <= state.maxBody) return { text: value, truncated: false };
    return { text: value.slice(0, state.maxBody), truncated: true };
  }

  function shapeOf(value, depth) {
    if (value === null) return "null";
    if (Array.isArray(value)) return value.length ? [depth > 3 ? "..." : shapeOf(value[0], depth + 1)] : [];
    const kind = typeof value;
    if (kind !== "object") return kind;
    if (depth > 3) return "object";
    const out = {};
    let count = 0;
    for (const key of Object.keys(value)) {
      if (count++ >= 30) break;
      out[key] = shapeOf(value[key], depth + 1);
    }
    return out;
  }

  function isJson(mime) {
    return /json/i.test(String(mime || ""));
  }

  function inspectBody(id, mime, text) {
    const record = { k: "body", id, size: text == null ? null : text.length, t: clock() };
    if (isJson(mime) && text != null && text.length <= MAX_SHAPE_BYTES) {
      try {
        record.shape = shapeOf(parse(text), 0);
      } catch (error) {
        record.shape = null;
      }
    }
    if (state.bodies && text != null) {
      const clipped = clip(text);
      record.body = clipped.text;
      record.truncated = clipped.truncated;
    }
    post(record);
  }

  function delay() {
    const ms = Number(state.latency) || 0;
    return ms > 0 ? new NativePromise((resolve) => setTimeout(resolve, ms)) : NativePromise.resolve();
  }

  function offlineError() {
    return new NativeTypeError("Failed to fetch: the network is offline");
  }

  function mockedResponse(route) {
    const response = route.response || {};
    const headers = new NativeHeaders();
    let mime = null;
    for (const [name, value] of headerList(response.headers || {})) {
      headers.set(name, value);
      if (name.toLowerCase() === "content-type") mime = value;
    }
    let body = response.body;
    if (body != null && typeof body !== "string") {
      body = stringify(body);
      if (!mime) {
        mime = "application/json";
        headers.set("content-type", mime);
      }
    }
    return { status: Number(response.status) || 200, headers, mime, body: body == null ? "" : body };
  }

  const originalFetch = win.fetch;
  if (typeof originalFetch === "function") {
    win.fetch = function fetch(input, init) {
      const id = ++sequence;
      const fromRequest = input && typeof input === "object" && "url" in input;
      let method = "GET";
      let url = "";
      try {
        method = String((init && init.method) || (fromRequest && input.method) || "GET").toUpperCase();
        url = absolute(fromRequest ? input.url : input);
      } catch (error) {
        url = "";
      }
      const record = wanted("fetch");
      if (record) {
        const request = { k: "req", id, type: "fetch", method, url, t: clock() };
        request.headers = headerList((init && init.headers) || (fromRequest && input.headers));
        if (state.bodies) request.body = clip(bodyText(init && init.body)).text;
        post(request);
      }
      const route = routeFor(url, method);
      if (state.offline) {
        if (record) post({ k: "fail", id, error: "offline", t: clock() });
        return NativePromise.reject(offlineError());
      }
      if (route && route.abort) {
        return delay().then(() => {
          if (record) post({ k: "fail", id, error: "aborted by route", mocked: true, t: clock() });
          throw new NativeTypeError("Failed to fetch: blocked by a route rule");
        });
      }
      if (route) {
        const mock = mockedResponse(route);
        return delay().then(() => {
          if (record) {
            post({ k: "res", id, status: mock.status, mime: mock.mime, headers: headerList(mock.headers), size: mock.body.length, mocked: true, t: clock() });
            inspectBody(id, mock.mime, mock.body);
          }
          return new NativeResponse(mock.body, { status: mock.status, headers: mock.headers });
        });
      }
      const args = arguments;
      const self = this;
      return delay().then(() => {
        let pending;
        try {
          pending = apply(originalFetch, self, args);
        } catch (error) {
          if (record) post({ k: "fail", id, error: String(error).slice(0, 200), t: clock() });
          throw error;
        }
        return pending.then(
          (response) => {
            if (!record) return response;
            const mime = response.headers.get("content-type");
            const length = Number(response.headers.get("content-length"));
            post({ k: "res", id, status: response.status, mime, headers: headerList(response.headers), size: Number.isFinite(length) && response.headers.get("content-length") !== null ? length : null, t: clock() });
            const json = isJson(mime) && (!Number.isFinite(length) || length <= MAX_SHAPE_BYTES || response.headers.get("content-length") === null);
            if (state.bodies || json) {
              try {
                response.clone().text().then((text) => inspectBody(id, mime, text), () => null);
              } catch (error) {
                return response;
              }
            }
            return response;
          },
          (error) => {
            if (record) post({ k: "fail", id, error: String(error).slice(0, 200), t: clock() });
            throw error;
          },
        );
      });
    };
  }

  const XHR = win.XMLHttpRequest;
  if (typeof XHR === "function") {
    const xhrOpen = XHR.prototype.open;
    const xhrSend = XHR.prototype.send;
    const xhrHeader = XHR.prototype.setRequestHeader;
    const metas = new WeakMap();
    XHR.prototype.open = function open(method, url) {
      metas.set(this, { method: String(method || "GET").toUpperCase(), url: absolute(url), headers: [] });
      return apply(xhrOpen, this, arguments);
    };
    XHR.prototype.setRequestHeader = function setRequestHeader(name, value) {
      const meta = metas.get(this);
      if (meta) meta.headers.push([String(name), String(value)]);
      return apply(xhrHeader, this, arguments);
    };
    XHR.prototype.send = function send(body) {
      const id = ++sequence;
      const meta = metas.get(this) || { method: "GET", url: "", headers: [] };
      const xhr = this;
      const record = wanted("xhr");
      if (record) {
        const request = { k: "req", id, type: "xhr", method: meta.method, url: meta.url, headers: meta.headers, t: clock() };
        if (state.bodies) request.body = clip(bodyText(body)).text;
        post(request);
      }
      const route = routeFor(meta.url, meta.method);
      if (state.offline || (route && route.abort)) {
        setTimeout(() => {
          if (record) post({ k: "fail", id, error: state.offline ? "offline" : "aborted by route", mocked: !state.offline, t: clock() });
          define(xhr, "readyState", { value: 4, configurable: true });
          define(xhr, "status", { value: 0, configurable: true });
          apply(dispatch, xhr, [new Event("readystatechange")]);
          apply(dispatch, xhr, [new ProgressEvent("error")]);
          apply(dispatch, xhr, [new ProgressEvent("loadend")]);
        }, Number(state.latency) || 0);
        return undefined;
      }
      if (route) {
        const mock = mockedResponse(route);
        setTimeout(() => {
          const headerText = headerList(mock.headers).map((pair) => pair[0] + ": " + pair[1]).join("\r\n");
          define(xhr, "readyState", { value: 4, configurable: true });
          define(xhr, "status", { value: mock.status, configurable: true });
          define(xhr, "statusText", { value: "OK", configurable: true });
          define(xhr, "responseText", { value: mock.body, configurable: true });
          let response = mock.body;
          if (xhr.responseType === "json") {
            try {
              response = parse(mock.body);
            } catch (error) {
              response = null;
            }
          }
          define(xhr, "response", { value: response, configurable: true });
          define(xhr, "responseURL", { value: meta.url, configurable: true });
          define(xhr, "getAllResponseHeaders", { value: () => headerText, configurable: true });
          define(xhr, "getResponseHeader", { value: (name) => mock.headers.get(name), configurable: true });
          if (record) {
            post({ k: "res", id, status: mock.status, mime: mock.mime, headers: headerList(mock.headers), size: mock.body.length, mocked: true, t: clock() });
            inspectBody(id, mock.mime, mock.body);
          }
          apply(dispatch, xhr, [new Event("readystatechange")]);
          if (typeof xhr.onreadystatechange === "function") xhr.onreadystatechange(new Event("readystatechange"));
          apply(dispatch, xhr, [new ProgressEvent("load")]);
          apply(dispatch, xhr, [new ProgressEvent("loadend")]);
        }, Number(state.latency) || 0);
        return undefined;
      }
      if (record) {
        let failure = null;
        for (const kind of ["error", "abort", "timeout"]) apply(listen, xhr, [kind, () => (failure = kind), { once: true }]);
        apply(listen, xhr, [
          "loadend",
          () => {
            if (failure || !xhr.status) {
              post({ k: "fail", id, error: failure || "network error", t: clock() });
              return;
            }
            const mime = xhr.getResponseHeader("content-type");
            let text = null;
            try {
              if (xhr.responseType === "" || xhr.responseType === "text") text = xhr.responseText;
              else if (xhr.responseType === "json") text = stringify(xhr.response);
            } catch (error) {
              text = null;
            }
            post({ k: "res", id, status: xhr.status, mime, headers: rawHeaders(xhr.getAllResponseHeaders()), size: text == null ? null : text.length, t: clock() });
            if (text != null && (state.bodies || isJson(mime))) inspectBody(id, mime, text);
          },
          { once: true },
        ]);
      }
      const args = arguments;
      const latency = Number(state.latency) || 0;
      if (latency > 0) {
        setTimeout(() => apply(xhrSend, xhr, args), latency);
        return undefined;
      }
      return apply(xhrSend, this, arguments);
    };
  }

  const NativeSocket = win.WebSocket;
  if (typeof NativeSocket === "function") {
    const Wrapped = function WebSocket(url, protocols) {
      const socket = protocols === undefined ? new NativeSocket(url) : new NativeSocket(url, protocols);
      if (!wanted("websocket")) return socket;
      const id = ++sequence;
      let sent = 0;
      let received = 0;
      post({ k: "req", id, type: "websocket", method: "GET", url: absolute(url), t: clock() });
      const sendFrame = socket.send;
      socket.send = function send() {
        sent++;
        return apply(sendFrame, socket, arguments);
      };
      apply(listen, socket, ["open", () => post({ k: "res", id, status: 101, mime: null, headers: [], size: null, t: clock() }), { once: true }]);
      apply(listen, socket, ["message", () => received++]);
      apply(listen, socket, ["error", () => post({ k: "fail", id, error: "websocket error", t: clock() }), { once: true }]);
      apply(listen, socket, ["close", () => post({ k: "ws", id, sent, received, t: clock() }), { once: true }]);
      return socket;
    };
    Wrapped.prototype = NativeSocket.prototype;
    for (const key of ["CONNECTING", "OPEN", "CLOSING", "CLOSED"]) define(Wrapped, key, { value: NativeSocket[key] });
    win.WebSocket = Wrapped;
  }

  function observeTiming() {
    if (typeof win.PerformanceObserver !== "function") return;
    try {
      const observer = new win.PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          const kind = entry.initiatorType || "other";
          if (kind === "fetch" || kind === "xmlhttprequest" || kind === "beacon") continue;
          if (!wanted(kind)) continue;
          post({ k: "timing", type: kind, url: entry.name, duration: Math.round(entry.duration), size: entry.transferSize || entry.encodedBodySize || null, status: entry.responseStatus || null, start: Math.round(performance.timeOrigin + entry.startTime) });
        }
      });
      observer.observe({ type: "resource", buffered: true });
    } catch (error) {
      return;
    }
  }
  observeTiming();

  let emulationInstalled = false;
  function installEmulation() {
    if (emulationInstalled) return;
    emulationInstalled = true;
    const nav = win.navigator;
    const navProto = Object.getPrototypeOf(nav);
    const getter = (target, name, read) => {
      try {
        define(target, name, { get: read, configurable: true });
      } catch (error) {
        return;
      }
    };
    getter(navProto, "language", function () {
      const e = state.emulation;
      return e && e.locale ? e.locale : nativeLanguage.call(this);
    });
    getter(navProto, "languages", function () {
      const e = state.emulation;
      return e && e.locale ? [e.locale] : nativeLanguages.call(this);
    });
    getter(navProto, "onLine", function () {
      return state.offline ? false : nativeOnline.call(this);
    });
    const NativeDateTimeFormat = Intl.DateTimeFormat;
    const PatchedDateTimeFormat = function DateTimeFormat(locales, options) {
      const e = state.emulation || {};
      const merged = Object.assign({}, options || {});
      if (e.timezone && !merged.timeZone) merged.timeZone = e.timezone;
      const locale = locales === undefined && e.locale ? e.locale : locales;
      return new NativeDateTimeFormat(locale, merged);
    };
    PatchedDateTimeFormat.prototype = NativeDateTimeFormat.prototype;
    PatchedDateTimeFormat.supportedLocalesOf = NativeDateTimeFormat.supportedLocalesOf;
    Intl.DateTimeFormat = PatchedDateTimeFormat;
    const NativeNumberFormat = Intl.NumberFormat;
    const PatchedNumberFormat = function NumberFormat(locales, options) {
      const e = state.emulation || {};
      return new NativeNumberFormat(locales === undefined && e.locale ? e.locale : locales, options);
    };
    PatchedNumberFormat.prototype = NativeNumberFormat.prototype;
    PatchedNumberFormat.supportedLocalesOf = NativeNumberFormat.supportedLocalesOf;
    Intl.NumberFormat = PatchedNumberFormat;
    const nativeNumberText = Number.prototype.toLocaleString;
    Number.prototype.toLocaleString = function toLocaleString(locales, options) {
      const e = state.emulation || {};
      return apply(nativeNumberText, this, [locales === undefined && e.locale ? e.locale : locales, options]);
    };
    const dateProto = Date.prototype;
    const nativeToLocaleString = dateProto.toLocaleString;
    const nativeToLocaleDate = dateProto.toLocaleDateString;
    const nativeToLocaleTime = dateProto.toLocaleTimeString;
    const localized = (native) =>
      function (locales, options) {
        const e = state.emulation || {};
        const merged = Object.assign({}, options || {});
        if (e.timezone && !merged.timeZone) merged.timeZone = e.timezone;
        return apply(native, this, [locales === undefined && e.locale ? e.locale : locales, merged]);
      };
    dateProto.toLocaleString = localized(nativeToLocaleString);
    dateProto.toLocaleDateString = localized(nativeToLocaleDate);
    dateProto.toLocaleTimeString = localized(nativeToLocaleTime);
    const nativeOffset = dateProto.getTimezoneOffset;
    dateProto.getTimezoneOffset = function getTimezoneOffset() {
      const e = state.emulation || {};
      if (!e.timezone) return apply(nativeOffset, this, []);
      try {
        const parts = new NativeDateTimeFormat("en-US", { timeZone: e.timezone, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" }).formatToParts(this);
        const get = (type) => Number((parts.find((part) => part.type === type) || {}).value);
        const asUtc = Date.UTC(get("year"), get("month") - 1, get("day"), get("hour") % 24, get("minute"), get("second"));
        return Math.round((Math.floor(this.getTime() / 1000) * 1000 - asUtc) / 60000);
      } catch (error) {
        return apply(nativeOffset, this, []);
      }
    };
    const nativeMatch = win.matchMedia;
    if (typeof nativeMatch === "function") {
      win.matchMedia = function matchMedia(query) {
        const e = state.emulation || {};
        const text = String(query);
        const result = apply(nativeMatch, this, arguments);
        const motion = /prefers-reduced-motion\s*:\s*(reduce|no-preference)/.exec(text);
        if (motion && e.reducedMotion) {
          const matches = motion[1] === e.reducedMotion;
          try {
            define(result, "matches", { value: matches, configurable: true });
          } catch (error) {
            return result;
          }
        }
        return result;
      };
    }
    const geo = nav.geolocation;
    if (geo) {
      const geoProto = Object.getPrototypeOf(geo);
      const nativeCurrent = geoProto.getCurrentPosition;
      const nativeWatch = geoProto.watchPosition;
      const position = () => {
        const g = state.emulation.geolocation;
        return { coords: { latitude: g.latitude, longitude: g.longitude, accuracy: g.accuracy || 10, altitude: null, altitudeAccuracy: null, heading: null, speed: null }, timestamp: clock() };
      };
      geoProto.getCurrentPosition = function getCurrentPosition(success, failure, options) {
        if (state.emulation && state.emulation.geolocation) {
          setTimeout(() => success(position()), 0);
          return undefined;
        }
        return apply(nativeCurrent, this, [success, failure, options]);
      };
      geoProto.watchPosition = function watchPosition(success, failure, options) {
        if (state.emulation && state.emulation.geolocation) {
          setTimeout(() => success(position()), 0);
          return 1;
        }
        return apply(nativeWatch, this, [success, failure, options]);
      };
    }
  }
  const languageDescriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(win.navigator), "language");
  const languagesDescriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(win.navigator), "languages");
  const onlineDescriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(win.navigator), "onLine");
  const nativeLanguage = languageDescriptor && languageDescriptor.get ? languageDescriptor.get : () => "en-US";
  const nativeLanguages = languagesDescriptor && languagesDescriptor.get ? languagesDescriptor.get : () => ["en-US"];
  const nativeOnline = onlineDescriptor && onlineDescriptor.get ? onlineDescriptor.get : () => true;

  function configure(next) {
    if (!next || typeof next !== "object") return;
    const wasOffline = state.offline;
    state.bodies = !!next.bodies;
    state.maxBody = Number(next.maxBody) > 0 ? Number(next.maxBody) : 65536;
    state.types = Array.isArray(next.types) && next.types.length ? next.types.map(String) : null;
    state.routes = Array.isArray(next.routes) ? next.routes : [];
    state.latency = Number(next.latency) || 0;
    state.offline = !!next.offline;
    state.emulation = next.emulation && typeof next.emulation === "object" ? next.emulation : null;
    if (state.emulation || state.offline) installEmulation();
    if (wasOffline !== state.offline && win.document.readyState !== "loading") {
      try {
        apply(dispatch, win, [new Event(state.offline ? "offline" : "online")]);
      } catch (error) {
        return;
      }
    }
  }

  if (config.settings) configure(config.settings);
  post({ k: "hello", top, t: clock() });
  send(stringify({ k: "hello", doc: token, top, t: clock() }));
})
