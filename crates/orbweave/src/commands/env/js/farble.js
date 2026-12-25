(function (config) {
  "use strict";
  const key = String((config && config.key) || "");
  if (!key) return;
  const apply = Reflect.apply;
  const define = Object.defineProperty;
  const describe = Object.getOwnPropertyDescriptor;
  const imul = Math.imul;
  const host = String(location.hostname || "").toLowerCase();
  const labels = host.split(".");
  const numeric = /^[0-9.]+$/.test(host) || host.includes(":");
  const site = numeric || labels.length < 3 ? host : labels.slice(-2).join(".");
  let seed = 2166136261;
  for (const char of key + "|" + site) seed = imul(seed ^ char.charCodeAt(0), 16777619) >>> 0;

  const masks = new WeakMap();
  const nativeToString = Function.prototype.toString;
  const toString = {
    toString() {
      return apply(nativeToString, masks.get(this) || this, []);
    },
  }.toString;
  masks.set(toString, nativeToString);
  define(Function.prototype, "toString", { ...describe(Function.prototype, "toString"), value: toString });

  function disguise(wrapped, original) {
    masks.set(wrapped, original);
    define(wrapped, "length", { value: original.length });
    return wrapped;
  }

  function wrap(target, name, make) {
    const proto = target && target.prototype;
    const descriptor = proto && describe(proto, name);
    if (!descriptor || typeof descriptor.value !== "function") return;
    const original = descriptor.value;
    define(proto, name, { ...descriptor, value: disguise(make(original), original) });
  }

  function hash(index) {
    return imul((index ^ seed) >>> 0, 2654435761) >>> 0;
  }

  function farblePixels(data) {
    if (!data || !data.length) return;
    for (let index = 0; index < data.length; index += 4) {
      const mixed = hash(index);
      if (mixed >>> 26 !== 0) continue;
      const channel = index + ((mixed >>> 8) % 3);
      data[channel] = data[channel] ^ 1;
    }
  }

  function farbleSamples(data) {
    if (!data || !data.length) return;
    for (let index = 0; index < data.length; index += 1) {
      data[index] = data[index] * (1 - (hash(index) / 4294967296) * 1e-4);
    }
  }

  const getImageData = CanvasRenderingContext2D.prototype.getImageData;
  const putImageData = CanvasRenderingContext2D.prototype.putImageData;
  const drawImage = CanvasRenderingContext2D.prototype.drawImage;
  const getContext = HTMLCanvasElement.prototype.getContext;
  const createElement = Document.prototype.createElement;
  const MAX_PIXELS = 16777216;

  wrap(CanvasRenderingContext2D, "getImageData", (original) => ({
    getImageData(...args) {
      const image = apply(original, this, args);
      farblePixels(image.data);
      return image;
    },
  }).getImageData);

  function farbledCopy(canvas) {
    const width = canvas.width;
    const height = canvas.height;
    if (!width || !height || width * height > MAX_PIXELS) return canvas;
    const copy = apply(createElement, document, ["canvas"]);
    copy.width = width;
    copy.height = height;
    const context = apply(getContext, copy, ["2d"]);
    if (!context) return canvas;
    apply(drawImage, context, [canvas, 0, 0]);
    const image = apply(getImageData, context, [0, 0, width, height]);
    farblePixels(image.data);
    apply(putImageData, context, [image, 0, 0]);
    return copy;
  }

  wrap(HTMLCanvasElement, "toDataURL", (original) => ({
    toDataURL(...args) {
      return apply(original, farbledCopy(this), args);
    },
  }).toDataURL);

  wrap(HTMLCanvasElement, "toBlob", (original) => ({
    toBlob(...args) {
      return apply(original, farbledCopy(this), args);
    },
  }).toBlob);

  for (const target of [window.WebGLRenderingContext, window.WebGL2RenderingContext]) {
    wrap(target, "readPixels", (original) => ({
      readPixels(...args) {
        const result = apply(original, this, args);
        const pixels = args[6];
        if (pixels instanceof Uint8Array || pixels instanceof Uint8ClampedArray) farblePixels(pixels);
        return result;
      },
    }).readPixels);
  }

  const farbledBuffers = new WeakSet();
  wrap(window.AudioBuffer, "getChannelData", (original) => ({
    getChannelData(...args) {
      const data = apply(original, this, args);
      if (!farbledBuffers.has(data)) {
        farbledBuffers.add(data);
        farbleSamples(data);
      }
      return data;
    },
  }).getChannelData);

  wrap(window.AudioBuffer, "copyFromChannel", (original) => ({
    copyFromChannel(...args) {
      const result = apply(original, this, args);
      farbleSamples(args[0]);
      return result;
    },
  }).copyFromChannel);

  wrap(window.AnalyserNode, "getFloatFrequencyData", (original) => ({
    getFloatFrequencyData(...args) {
      const result = apply(original, this, args);
      farbleSamples(args[0]);
      return result;
    },
  }).getFloatFrequencyData);

  const cores = describe(Navigator.prototype, "hardwareConcurrency");
  if (cores && typeof cores.get === "function") {
    const original = cores.get;
    const getter = {
      get hardwareConcurrency() {
        const real = apply(original, this, []);
        return Math.min(real, 2 + (seed % Math.max(1, real - 1)));
      },
    };
    const wrapped = describe(getter, "hardwareConcurrency").get;
    define(Navigator.prototype, "hardwareConcurrency", { ...cores, get: disguise(wrapped, original) });
  }
})
