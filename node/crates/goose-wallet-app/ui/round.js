/* Some Linux WebKitGTK builds lose accelerated curves. Keep native curves and enlarge affected paths. */
(() => {
  'use strict';
  if (typeof HTMLCanvasElement === 'undefined' || !navigator.userAgent.includes('Linux') || navigator.userAgent.includes('Android')) return;

  const proto = HTMLCanvasElement.prototype, getContext = proto.getContext;
  const turn = 2 * Math.PI;
  function fixCurves(p) {
    // Only small paths break. A separate zero-width rectangle offscreen
    // enlarges the bounds without connecting to the visible curves.
    // It moves the current point. Call beginPath before adding geometry
    // after fill, stroke or clip. Path2D objects are not covered.
    for (const name of ['fill', 'stroke', 'clip']) {
      const native = p[name];
      p[name] = function (...args) {
        if (!args.length || (name !== 'stroke' && typeof args[0] === 'string')) {
          const { a, b, c, d, e, f } = this.getTransform().inverse();
          if (Number.isFinite(a)) this.rect(e - 512 * (a + c), f - 512 * (b + d), 0, 1);
        }
        return native.apply(this, args);
      };
    }
  }

  let checked = false;
  proto.getContext = function (...args) {
    if (args[0] === '2d' && !checked) {
      checked = true;
      proto.getContext = getContext;
      try {
        const canvas = document.createElement('canvas');
        canvas.width = canvas.height = 200;
        const ctx = getContext.call(canvas, '2d');
        if (ctx) {
          ctx.beginPath();
          ctx.arc(100, 100, 80, 0, turn);
          ctx.clip();
          ctx.fillRect(0, 0, 200, 200);
          if (ctx.getImageData(100, 100, 1, 1).data[3] === 0) fixCurves(CanvasRenderingContext2D.prototype);
        }
      } catch {}
    }
    return getContext.apply(this, args);
  };
})();
