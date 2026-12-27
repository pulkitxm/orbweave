(function () {
  var notes = document.getElementById('notes');
  function wall() {
    return performance.timeOrigin + performance.now();
  }
  function seen(kind) {
    var at = wall();
    requestAnimationFrame(function () {
      setTimeout(function () {
        var body = { kind: kind, query: location.search, at_ms: at, painted_ms: wall(), length: notes.value.length };
        fetch('/beacon', { method: 'POST', body: JSON.stringify(body), keepalive: true }).catch(function () {});
      }, 0);
    });
  }
  notes.addEventListener('input', function () {
    seen('typed');
  });
  document.addEventListener('visibilitychange', function () {
    if (document.visibilityState === 'visible') {
      notes.focus();
      seen('shown');
    }
  });
})();
