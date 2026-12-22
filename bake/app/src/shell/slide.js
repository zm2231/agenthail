(function (step, by) {
  const held = window.agenthailSlide || (window.agenthailSlide = {});
  const root = document.scrollingElement || document.documentElement;
  const points = (window.visualViewport && window.visualViewport.scale) || 1;
  const moves = (e) => e.scrollHeight > e.clientHeight + 1 && (e === root || /auto|scroll|overlay/.test(getComputedStyle(e).overflowY));
  const under = (x) => {
    let e = document.elementFromPoint(x, innerHeight * by);
    while (e && !moves(e)) e = e.parentElement;
    return e;
  };
  const to = (top) => held.list.scrollTo({ top, behavior: "instant" });
  if (step === "down") {
    cancelAnimationFrame(held.frame);
    held.list = under(innerWidth - 24) || under(innerWidth / 2) || root;
    held.from = held.list.scrollTop;
  } else if (!held.list) {
    return;
  } else if (step === "move") {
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