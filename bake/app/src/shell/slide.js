(function (step, by) {
  const held = window.agenthailSlide || (window.agenthailSlide = {});
  const root = document.scrollingElement || document.documentElement;
  const points = (window.visualViewport && window.visualViewport.scale) || 1;
  const moves = (e) => e.scrollHeight > e.clientHeight + 1 && (e === root || /auto|scroll|overlay/.test(getComputedStyle(e).overflowY));
  const under = (x, y) => {
    let e = document.elementFromPoint(innerWidth * x, innerHeight * y);
    while (e && !moves(e)) e = e.parentElement;
    return e;
  };
  const most = () => {
    const seen = new Map();
    for (let i = 0; i < 144; i++) {
      const e = under(((i % 12) + 0.5) / 12, (Math.floor(i / 12) + 0.5) / 12);
      if (e) seen.set(e, (seen.get(e) || 0) + 1);
    }
    return [...seen].sort((a, b) => b[1] - a[1])[0]?.[0];
  };
  const to = (top) => held.list.scrollTo({ top, behavior: "instant" });
  if (step === "down") {
    cancelAnimationFrame(held.frame);
    held.list = under(1 - 24 / innerWidth, by) || under(0.5, by) || most() || root;
    held.from = null;
  } else if (!held.list) {
    return;
  } else if (step === "move") {
    if (held.from === null) held.from = held.list.scrollTop;
    to(held.from - by / points);
  } else {
    let [speed, last, top] = [by / points / 1000, performance.now(), held.list.scrollTop];
    const coast = (now) => {
      const ms = Math.max(0, now - last);
      last = now;
      top -= speed * ms;
      speed *= Math.pow(0.998, ms);
      to(top);
      if (Math.abs(speed) > 0.02) held.frame = requestAnimationFrame(coast);
    };
    held.frame = requestAnimationFrame(coast);
  }
})