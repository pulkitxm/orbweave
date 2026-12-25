(function () {
  var painted = false;
  function post(kind, fcp, how) {
    var nav = performance.getEntriesByType('navigation')[0] || {};
    var body = {
      kind: kind,
      how: how,
      path: location.pathname,
      query: location.search,
      origin: performance.timeOrigin,
      fcp: fcp,
      dcl: nav.domContentLoadedEventEnd || null,
      load: nav.loadEventEnd || null,
      visibility: document.visibilityState,
      w: innerWidth,
      h: innerHeight,
      dpr: devicePixelRatio,
      nodes: document.getElementsByTagName('*').length,
      ua: navigator.userAgent
    };
    try {
      fetch('/beacon', { method: 'POST', body: JSON.stringify(body), keepalive: true })
        .then(function (reply) { return reply.status === 200 ? reply.json() : null; })
        .then(function (step) {
          if (step) {
            setTimeout(function () { location.assign(step.next); }, step.after_ms);
          }
        })
        .catch(function () {});
    } catch (e) {}
  }
  function paint(fcp, how) {
    if (painted) {
      return;
    }
    painted = true;
    post('paint', fcp, how);
  }
  try {
    new PerformanceObserver(function (list) {
      list.getEntries().forEach(function (entry) {
        if (entry.name === 'first-contentful-paint') {
          post('fcp', entry.startTime, 'fcp');
          paint(entry.startTime, 'fcp');
        }
      });
    }).observe({ type: 'paint', buffered: true });
  } catch (e) {}
  window.addEventListener('load', function () {
    setTimeout(function () {
      post('load', null, 'load');
      requestAnimationFrame(function () {
        requestAnimationFrame(function () {
          var now = performance.now();
          paint(now, 'raf');
          post('frame', now, 'raf');
        });
      });
    }, 0);
  });
})();
