(function () {
  "use strict";
  const proto = HTMLMediaElement.prototype;
  const play = Object.getOwnPropertyDescriptor(proto, "play");
  const pause = proto.pause;
  const started = new WeakSet();

  function allowed(media) {
    if (navigator.userActivation && navigator.userActivation.isActive) started.add(media);
    return started.has(media);
  }

  const value = new Proxy(play.value, {
    apply(target, media, args) {
      if (!(media instanceof HTMLMediaElement) || allowed(media)) return Reflect.apply(target, media, args);
      return Promise.reject(new DOMException("play() needs a click or a key press first", "NotAllowedError"));
    },
  });
  Object.defineProperty(proto, "play", { ...play, value });

  addEventListener(
    "play",
    (event) => {
      if (event.target instanceof HTMLMediaElement && !allowed(event.target)) Reflect.apply(pause, event.target, []);
    },
    true,
  );
})
