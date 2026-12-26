(function (config) {
  "use strict";

  function protect(seed, signal) {
    "use strict";
    const scope = globalThis;
    const [first, second] = seed;
    const { apply, construct } = Reflect;
    const { Blob, OffscreenCanvas, Proxy, Uint8Array, Uint8ClampedArray, Uint32Array } = scope;
    const { imul, trunc, min } = Math;
    const define = Object.defineProperty;
    const describe = Object.getOwnPropertyDescriptor;
    const HIGH_BITS = 0xfefefefe | 0;
    const MAX_PIXELS = 16777216;
    const RGBA = 6408;
    const UNSIGNED_BYTE = 5121;
    const PACK = { buffer: 35051, bound: 35053, layout: [3330, 3332, 3331] };

    function mix(value, other) {
      let mixed = imul(value ^ first, 2654435761);
      mixed = imul(mixed ^ (mixed >>> 15) ^ other ^ second, 2246822519);
      mixed = imul(mixed ^ (mixed >>> 13), 3266489917);
      return (mixed ^ (mixed >>> 16)) >>> 0;
    }

    function member(owner, name) {
      return scope[owner] && describe(scope[owner].prototype, name);
    }

    function native(owner, name) {
      const { value, get } = member(owner, name) || {};
      return (self, ...args) => apply(value || get, self, args);
    }

    const originals = new WeakMap();
    const [remember, original] = [native("WeakMap", "set"), native("WeakMap", "get")];
    const sourceOf = Function.prototype.toString;

    function replace(owner, name, handler) {
      const descriptor = owner && describe(owner, name);
      const kind = descriptor && (descriptor.get ? "get" : "value");
      if (!kind || typeof descriptor[kind] !== "function") return;
      const replacement = new Proxy(descriptor[kind], typeof handler === "function" ? { apply: handler } : handler);
      remember(originals, replacement, descriptor[kind]);
      descriptor[kind] = replacement;
      define(owner, name, descriptor);
    }

    function wrap(owner, name, handler) {
      replace(scope[owner] && scope[owner].prototype, name, handler);
    }

    wrap("Function", "toString", (read, self, args) => apply(read, original(originals, self) || self, args));

    function blend(bytes, start, width, height, stride, column) {
      if ((bytes.byteOffset + start) % 4 || stride % 4) {
        const copy = bytes.slice(start);
        const changed = blend(copy, 0, width, height, stride, column);
        bytes.set(copy, start);
        return changed;
      }
      const pixels = new Uint32Array(bytes.buffer, bytes.byteOffset + start, trunc((bytes.byteLength - start) / 4));
      const before = column && new Uint32Array(column.buffer, column.byteOffset, height);
      let changed = false;
      for (let row = 0; row < height; row += 1) {
        const from = (row * stride) / 4;
        const end = min(from + width, pixels.length);
        let left = (before ? before[row] : pixels[from]) & HIGH_BITS;
        for (let index = from; index < end; index += 1) {
          const pixel = pixels[index];
          const high = pixel & HIGH_BITS;
          if (high === left) continue;
          const mixed = mix(high, left);
          left = high;
          if (mixed & 7 || pixel >>> 24 === 0) continue;
          const bit = 1 << (((mixed >>> 4) % 3) * 8);
          pixels[index] = mixed & 8 ? pixel | bit : pixel & ~bit;
          changed = true;
        }
      }
      return changed;
    }

    function swap(bytes) {
      for (let index = 0; bytes && index + 3 < bytes.length; index += 4) [bytes[index], bytes[index + 2]] = [bytes[index + 2], bytes[index]];
    }

    const word = new Uint32Array(1);
    const sample = new Float32Array(word.buffer);
    function blur(samples) {
      let before = 0;
      for (let index = 0; index < samples.length; index += 1) {
        const value = samples[index];
        if (value === before || !Number.isFinite(value)) continue;
        before = value;
        sample[0] = value;
        samples[index] = value * (1 + (mix(word[0], 0) / 4294967296 - 0.5) * 2e-5);
      }
    }

    function nudge(levels) {
      let before = levels[0] >> 1;
      for (let index = 0; index < levels.length; index += 1) {
        const high = levels[index] >> 1;
        if (high === before) continue;
        const mixed = mix(high, before);
        before = high;
        if (!(mixed & 7)) levels[index] = (high << 1) | ((mixed >>> 3) & 1);
      }
    }

    let window = 0;
    let spared = 0;
    const now = native("Performance", "now");
    function picks(width, height) {
      if (width * height > 100) return false;
      const time = trunc(now(performance) / 100);
      if (time !== window) [window, spared] = [time, 0];
      spared += 1;
      return spared <= 16;
    }

    const imageData = native("ImageData", "data");
    const imageWidth = native("ImageData", "width");
    const imageHeight = native("ImageData", "height");
    const surface = (canvas, context) => ({
      context: native(canvas, "getContext"),
      draw: native(context, "drawImage"),
      read: native(context, "getImageData"),
      write: native(context, "putImageData"),
      width: native(canvas, "width"),
      height: native(canvas, "height"),
    });
    const element = surface("HTMLCanvasElement", "CanvasRenderingContext2D");
    const offscreen = surface("OffscreenCanvas", "OffscreenCanvasRenderingContext2D");

    for (const owner of ["CanvasRenderingContext2D", "OffscreenCanvasRenderingContext2D"]) {
      wrap(owner, "getImageData", (read, self, args) => {
        const image = apply(read, self, args);
        const bytes = imageData(image);
        const [width, height] = [imageWidth(image), imageHeight(image)];
        if (!(bytes instanceof Uint8ClampedArray) || picks(width, height)) return image;
        const [left, top] = [0, 1].map((axis) => trunc(args[axis]) + min(0, trunc(args[axis + 2])));
        const column = left > 0 ? imageData(apply(read, self, [left - 1, top, 1, height, ...args.slice(4)])) : null;
        blend(bytes, 0, width, height, width * 4, column);
        return image;
      });
    }

    const createElement = native("Document", "createElement");
    function sheet(own, width, height) {
      if (own === offscreen) return new OffscreenCanvas(width, height);
      const copy = createElement(document, "canvas");
      copy.width = width;
      copy.height = height;
      return copy;
    }

    function blended(canvas, own) {
      try {
        const [width, height] = [own.width(canvas), own.height(canvas)];
        if (!width || !height || width * height > MAX_PIXELS) return canvas;
        const copy = sheet(own, width, height);
        const context = own.context(copy, "2d", { willReadFrequently: true });
        own.draw(context, canvas, 0, 0);
        const image = own.read(context, 0, 0, width, height);
        if (!blend(imageData(image), 0, width, height, width * 4, null)) return canvas;
        own.write(context, image, 0, 0);
        return copy;
      } catch (_) {
        return canvas;
      }
    }

    wrap("HTMLCanvasElement", "toDataURL", (encode, self, args) => apply(encode, blended(self, element), args));
    wrap("HTMLCanvasElement", "toBlob", (encode, self, args) => apply(encode, blended(self, element), args));
    wrap("OffscreenCanvas", "convertToBlob", (encode, self, args) => apply(encode, blended(self, offscreen), args));

    let glass = false;
    function protectGlass() {
      glass = true;
      for (const owner of ["WebGLRenderingContext", "WebGL2RenderingContext"]) {
        const newer = owner === "WebGL2RenderingContext";
        const [parameter, store] = [native(owner, "getParameter"), native(owner, "pixelStorei")];
        const [bind, fetch, fill] = [native(owner, "bindBuffer"), native(owner, "getBufferSubData"), native(owner, "bufferSubData")];
        wrap(owner, "readPixels", (read, self, args) => {
          const result = apply(read, self, args);
          const [x, y, width, height, format, type, target, offset = 0] = args;
          if (format !== RGBA || type !== UNSIGNED_BYTE || !(width > 0 && height > 0) || picks(width, height)) return result;
          const names = newer ? PACK.layout : [];
          const layout = names.map((name) => parameter(self, name));
          const buffer = newer ? parameter(self, PACK.bound) : null;
          const [length = 0, pixels = 0, rows = 0] = layout;
          const stride = (length || width) * 4;
          const skipped = rows * stride + pixels * 4;
          const size = stride * (height - 1) + width * 4;
          const column = x > 0 ? new Uint8Array(height * 4) : null;
          if (column) {
            names.forEach((name) => store(self, name, 0));
            if (buffer) bind(self, PACK.buffer, null);
            apply(read, self, [x - 1, y, 1, height, format, type, column]);
            if (buffer) bind(self, PACK.buffer, buffer);
            names.forEach((name, index) => store(self, name, layout[index]));
          }
          if (buffer) {
            const bytes = new Uint8Array(size);
            fetch(self, PACK.buffer, target + skipped, bytes);
            if (blend(bytes, 0, width, height, stride, column)) fill(self, PACK.buffer, target + skipped, bytes);
          } else if (ArrayBuffer.isView(target)) {
            const start = target.byteOffset + offset * (target.BYTES_PER_ELEMENT || 1);
            const bytes = new Uint8Array(target.buffer, start, target.byteOffset + target.byteLength - start);
            if (bytes.length >= skipped + size) blend(bytes, skipped, width, height, stride, column);
          }
          return result;
        });
      }
    }
    for (const owner of ["HTMLCanvasElement", "OffscreenCanvas"]) {
      wrap(owner, "getContext", (create, self, args) => {
        const context = apply(create, self, args);
        if (!glass && typeof args[0] === "string" && args[0] !== "2d") protectGlass();
        return context;
      });
    }

    const [frameFormat, frameArea] = [native("VideoFrame", "format"), native("VideoFrame", "visibleRect")];
    wrap("VideoFrame", "copyTo", async (copy, self, args) => {
      const layout = await apply(copy, self, args);
      const [target, options] = args;
      const format = (options && options.format) || frameFormat(self);
      const area = (options && options.rect) || frameArea(self);
      if (!area || !/^(RGB|BGR)[AX]$/.test(format)) return layout;
      const { x = 0, y = 0, width, height } = area;
      const column = x > 0 ? new Uint8Array(height * 4) : null;
      if (column) await apply(copy, self, [column, { ...options, layout: undefined, rect: { x: x - 1, y, width: 1, height } }]);
      const bytes = ArrayBuffer.isView(target) ? new Uint8Array(target.buffer, target.byteOffset, target.byteLength) : new Uint8Array(target);
      const reversed = format.startsWith("BGR");
      if (reversed) [bytes, column].forEach(swap);
      blend(bytes, layout[0].offset, width, height, layout[0].stride, column);
      if (reversed) swap(bytes);
      return layout;
    });

    const rendered = new WeakSet();
    const [note, noted] = [native("WeakSet", "add"), native("WeakSet", "has")];
    const channel = native("AudioBuffer", "getChannelData");
    function blurred(buffer) {
      if (noted(rendered, buffer)) return buffer;
      note(rendered, buffer);
      for (let index = 0; index < buffer.numberOfChannels; index += 1) blur(channel(buffer, index));
      return buffer;
    }
    wrap("OfflineAudioContext", "startRendering", async (render, self, args) => blurred(await apply(render, self, args)));
    wrap("OfflineAudioCompletionEvent", "renderedBuffer", (read, self) => blurred(apply(read, self, [])));
    for (const [name, soften] of [
      ["getFloatFrequencyData", blur],
      ["getFloatTimeDomainData", blur],
      ["getByteFrequencyData", nudge],
      ["getByteTimeDomainData", nudge],
    ]) {
      wrap("AnalyserNode", name, (read, self, args) => {
        apply(read, self, args);
        soften(args[0]);
      });
    }

    const owner = scope.Navigator ? "Navigator" : "WorkerNavigator";
    const common = (cores) => (cores < 4 ? 2 : cores < 8 ? 4 : 8);
    if (common(navigator.hardwareConcurrency) !== navigator.hardwareConcurrency) {
      wrap(owner, "hardwareConcurrency", (read, self) => common(apply(read, self, [])));
    }
    if (signal && !("globalPrivacyControl" in navigator)) {
      const shape = { get globalPrivacyControl() { return true; } };
      define(scope[owner].prototype, "globalPrivacyControl", describe(shape, "globalPrivacyControl"));
    }

    if (typeof scope.Worker !== "function") return;
    const blobs = new Map();
    const { createObjectURL, revokeObjectURL } = URL;
    const setup = () => `(${apply(sourceOf, protect, [])})([${first},${second}],${signal});`;
    replace(URL, "createObjectURL", {
      apply(create, self, args) {
        const address = apply(create, self, args);
        if (args[0] instanceof Blob) blobs.set(address, args[0]);
        return address;
      },
    });
    replace(URL, "revokeObjectURL", {
      apply(revoke, self, args) {
        blobs.delete(String(args[0]));
        return apply(revoke, self, args);
      },
    });

    function prepared(address) {
      const data = /^(data:[^,]*,)(.*)$/is.exec(address);
      if (!data) return address;
      const [, head, body] = data;
      return head + (/;\s*base64\s*,$/i.test(head) ? btoa(setup() + atob(decodeURIComponent(body))) : encodeURIComponent(setup()) + body);
    }

    replace(scope, "Worker", {
      construct(create, args, caller) {
        if (!args.length) return construct(create, args, caller);
        const given = String(args[0]);
        const blob = blobs.get(given);
        const address = blob ? apply(createObjectURL, URL, [new Blob([setup(), blob], { type: blob.type })]) : prepared(given);
        if (address === given) return construct(create, args, caller);
        try {
          return construct(create, [address, ...args.slice(1)], caller);
        } catch (_) {
          return construct(create, args, caller);
        } finally {
          if (blob) apply(revokeObjectURL, URL, [address]);
        }
      },
    });
    define(scope.Worker.prototype, "constructor", { ...describe(scope.Worker.prototype, "constructor"), value: scope.Worker });
  }

  function digest([low, high], text) {
    let a = low;
    let b = high;
    let c = low ^ 0x6c796765;
    let d = high ^ 0x74656462;
    function mix(rounds) {
      for (let count = 0; count < rounds; count += 1) {
        a = (a + b) | 0;
        b = ((b << 5) | (b >>> 27)) ^ a;
        a = (a << 16) | (a >>> 16);
        c = (c + d) | 0;
        d = ((d << 8) | (d >>> 24)) ^ c;
        a = (a + d) | 0;
        d = ((d << 7) | (d >>> 25)) ^ a;
        c = (c + b) | 0;
        b = ((b << 13) | (b >>> 19)) ^ c;
        c = (c << 16) | (c >>> 16);
      }
    }
    for (let at = 0; at <= text.length; at += 4) {
      let word = at + 4 > text.length ? text.length << 24 : 0;
      for (let index = 0; index < 4 && at + index < text.length; index += 1) word |= text.charCodeAt(at + index) << (index * 8);
      d ^= word;
      mix(2);
      a ^= word;
    }
    c ^= 238;
    mix(4);
    const first = b ^ d;
    b ^= 221;
    mix(4);
    return [first, b ^ d];
  }

  const outer = location.ancestorOrigins || [];
  const origin = outer.length ? outer[outer.length - 1] : location.origin === "null" ? self.origin : location.origin;
  const host = origin.split("/")[2];
  protect(host ? digest(config.key, host.replace(/:\d+$/, "")) : Array.from(crypto.getRandomValues(new Uint32Array(2))), config.signal);
})
