(function (root) {
  'use strict';

  const SVG = 'http://www.w3.org/2000/svg';

  const PATHS = {
    sidebar: 'M2.5 3.5h11a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1zM6 3.5v9',
    back: 'M10 3.5L5.5 8l4.5 4.5',
    forward: 'M6 3.5L10.5 8 6 12.5',
    reload: 'M13 8a5 5 0 1 1-1.5-3.6M13 2.8v2.6h-2.6',
    stop: 'M4 4l8 8M12 4l-8 8',
    plus: 'M8 3v10M3 8h10',
    pause: 'M5.5 3.5v9M10.5 3.5v9',
    play: 'M5 3.5l7 4.5-7 4.5z',
    expand: 'M9.5 2.5h4v4M13.5 2.5L9 7M6.5 13.5h-4v-4M2.5 13.5L7 9',
    close: 'M4.5 4.5l7 7M11.5 4.5l-7 7',
    search: 'M7 12a5 5 0 1 0 0-10 5 5 0 0 0 0 10zM10.6 10.6L14 14',
    globe: 'M8 14.5a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM1.5 8h13M8 1.5c1.8 1.8 2.6 4 2.6 6.5S9.8 12.7 8 14.5M8 1.5C6.2 3.3 5.4 5.5 5.4 8s.8 4.7 2.6 6.5',
    speaker: 'M2.5 6h2.2L8 3.3v9.4L4.7 10H2.5zM10.5 5.8a3 3 0 0 1 0 4.4M12.3 4a5.6 5.6 0 0 1 0 8',
    muted: 'M2.5 6h2.2L8 3.3v9.4L4.7 10H2.5zM10.5 6l3.5 4M14 6l-3.5 4',
    folder: 'M1.8 4.2a1 1 0 0 1 1-1h3.4l1.4 1.5h5.6a1 1 0 0 1 1 1v6.6a1 1 0 0 1-1 1H2.8a1 1 0 0 1-1-1z',
    newfolder: 'M1.8 4.2a1 1 0 0 1 1-1h3.4l1.4 1.5h5.6a1 1 0 0 1 1 1v6.6a1 1 0 0 1-1 1H2.8a1 1 0 0 1-1-1zM8 6.9v4M6 8.9h4',
    chevron: 'M6 4l4 4-4 4',
    download: 'M8 2.5v8M4.8 7.5L8 10.7l3.2-3.2M3 13.5h10',
    gear: 'M2.5 5h5.7M11.8 5h1.7M2.5 11h1.7M7.8 11h5.7M10 6.8a1.8 1.8 0 1 0 0-3.6 1.8 1.8 0 0 0 0 3.6zM6 12.8a1.8 1.8 0 1 0 0-3.6 1.8 1.8 0 0 0 0 3.6z',
    star: 'M8 2l1.8 3.8 4.1.5-3 2.8.8 4.1L8 11.2l-3.7 2 .8-4.1-3-2.8 4.1-.5z',
    pin: 'M9.5 2.5l4 4-2 .8-2.4 2.4.4 2.8-1 1-2.4-2.4L3 14.2M6.1 10.1L3.6 7.6l1-1 2.8.4 2.4-2.4z',
    link: 'M6.8 9.2a2.6 2.6 0 0 0 3.7 0l2.2-2.2a2.6 2.6 0 0 0-3.7-3.7l-.9.9M9.2 6.8a2.6 2.6 0 0 0-3.7 0L3.3 9a2.6 2.6 0 0 0 3.7 3.7l.9-.9',
    duplicate: 'M5.5 5.5h7a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1zM2.5 10V3.5a1 1 0 0 1 1-1H10',
    move: 'M2.5 8h9M8.5 4.5L12 8l-3.5 3.5M14 3v10',
    palette: 'M8 1.8a6.2 6.2 0 1 0 0 12.4c1 0 1.3-.7 1-1.5-.4-1 .1-1.9 1.2-1.9h1.6a2.4 2.4 0 0 0 2.4-2.4C14.2 4.6 11.4 1.8 8 1.8zM4.8 7.2h.01M6.6 4.6h.01M9.6 4.6h.01',
    tabs: 'M2 5.5h12M2.5 2.5h11a.5.5 0 0 1 .5.5v10a.5.5 0 0 1-.5.5h-11A.5.5 0 0 1 2 13V3a.5.5 0 0 1 .5-.5zM6 2.5v3',
    shield: 'M8 1.8l5.2 2v3.6c0 3.2-2.2 5.6-5.2 6.8-3-1.2-5.2-3.6-5.2-6.8V3.8z',
    agent: 'M5 5.5h6a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2zM8 5.5V3M8 3h.01M6 9h.01M10 9h.01',
    cloud: 'M4.5 12.5a3 3 0 0 1-.4-6A4.2 4.2 0 0 1 12.2 6a3.3 3.3 0 0 1-.4 6.5z',
    check: 'M3.5 8.5l3 3 6-7',
    more: 'M3.5 8h.01M8 8h.01M12.5 8h.01',
    lock: 'M4.5 7h7a1 1 0 0 1 1 1v4.5a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM5.5 7V5a2.5 2.5 0 0 1 5 0v2',
    reset: 'M3 8a5 5 0 1 0 1.5-3.6M3 2.8v2.6h2.6',
    trash: 'M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.2a1 1 0 0 0 1 .8h3.8a1 1 0 0 0 1-.8l.6-8.2',
    edit: 'M10.5 2.8l2.7 2.7-7.4 7.4H3.1v-2.7z',
    hand: 'M5.5 8V3.6a1 1 0 0 1 2 0V7.5M7.5 7V2.6a1 1 0 0 1 2 0V7M9.5 7V3.6a1 1 0 0 1 2 0V9a5 5 0 0 1-5 5 4 4 0 0 1-3.4-1.9L1.8 9.9a1 1 0 0 1 1.7-1L5.5 11',
    key: 'M5.8 10.2a3.2 3.2 0 1 1 2.3-.9L14 15.2M11.5 12.7l1.4-1.4',
    up: 'M4 10l4-4 4 4',
    down: 'M4 6l4 4 4-4',
    folderopen: 'M1.8 11.8V4.2a1 1 0 0 1 1-1h3.4l1.4 1.5h4.6a1 1 0 0 1 1 1v1M1.8 11.8l1.6-4.3a1 1 0 0 1 .9-.6h9.4a.6.6 0 0 1 .6.8l-1.5 4.4a1 1 0 0 1-.9.7H2.8a1 1 0 0 1-1-1z',
    location: 'M8 14.5s4.8-4.2 4.8-8A4.8 4.8 0 0 0 3.2 6.5c0 3.8 4.8 8 4.8 8zM8 8.2a1.7 1.7 0 1 0 0-3.4 1.7 1.7 0 0 0 0 3.4z',
    camera: 'M2.5 5h7.5a1 1 0 0 1 1 1v4.5a1 1 0 0 1-1 1H2.5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM11 7.4l3.5-2v6l-3.5-2',
    mic: 'M8 10a2.2 2.2 0 0 0 2.2-2.2V4.2a2.2 2.2 0 0 0-4.4 0v3.6A2.2 2.2 0 0 0 8 10zM4 7.8a4 4 0 0 0 8 0M8 11.8v2.4',
    bell: 'M4 11V7.5a4 4 0 0 1 8 0V11l1.2 1.3H2.8zM6.6 13.6a1.5 1.5 0 0 0 2.8 0',
    archive: 'M2 3.5h12v3H2zM3 6.5v6a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1v-6M6.5 9h3',
    split: 'M2.5 2.5h11a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1zM8 2.5v11',
    moon: 'M13.5 9.6A5.5 5.5 0 0 1 6.4 2.5a5.5 5.5 0 1 0 7.1 7.1z',
    warning: 'M8 2.2l6.2 11H1.8zM8 6.5v3M8 11.5h.01',
    file: 'M4 1.8h5l3 3v9.4H4zM9 1.8v3h3',
    history: 'M2.5 8a5.5 5.5 0 1 0 1.6-3.9M2.5 2.8v2.6h2.6M8 5v3.2l2.2 1.3',
    card: 'M2.5 3.5h11a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1zM1.5 6.5h13M4 10h2.5',
    keyboard: 'M2.5 4h11a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM4.2 6.7h.01M6.7 6.7h.01M9.3 6.7h.01M11.8 6.7h.01M5.5 9.5h5',
    bolt: 'M8.8 1.8L3.5 9h4l-.6 5.2L12.5 7h-4z',
    print: 'M4.5 6V2.5h7V6M4.5 11.5h-2v-5h11v5h-2M4.5 9.5h7v4h-7z',
  };

  function install(doc) {
    if (doc.getElementById('orb-icons')) return;
    const sprite = doc.createElementNS(SVG, 'svg');
    sprite.setAttribute('id', 'orb-icons');
    sprite.setAttribute('aria-hidden', 'true');
    sprite.style.display = 'none';
    for (const name of Object.keys(PATHS)) {
      const symbol = doc.createElementNS(SVG, 'symbol');
      symbol.setAttribute('id', 'i-' + name);
      symbol.setAttribute('viewBox', '0 0 16 16');
      const path = doc.createElementNS(SVG, 'path');
      path.setAttribute('d', PATHS[name]);
      symbol.appendChild(path);
      sprite.appendChild(symbol);
    }
    doc.body.insertBefore(sprite, doc.body.firstChild);
  }

  function icon(doc, name, className) {
    const svg = doc.createElementNS(SVG, 'svg');
    svg.setAttribute('class', 'icon' + (className ? ' ' + className : ''));
    svg.setAttribute('aria-hidden', 'true');
    const use = doc.createElementNS(SVG, 'use');
    use.setAttribute('href', '#i-' + (PATHS[name] ? name : 'globe'));
    svg.appendChild(use);
    return svg;
  }

  function hydrate(doc) {
    doc.querySelectorAll('[data-icon]').forEach((el) => {
      if (!el.querySelector('svg.icon')) el.insertBefore(icon(doc, el.getAttribute('data-icon')), el.firstChild);
    });
  }

  root.OrbIcons = { PATHS, install, icon, hydrate };
})(globalThis);
