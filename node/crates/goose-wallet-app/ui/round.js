/* Some Linux WebKitGTK versions break canvas clipping with acceleration. Use software drawing when the probe fails. */
(() => {
  'use strict';
  if (typeof HTMLCanvasElement === 'undefined' || !navigator.userAgent.includes('Linux') || navigator.userAgent.includes('Android')) return;

  const proto = HTMLCanvasElement.prototype, getContext = proto.getContext;
  let broken;
  proto.getContext = function (...args) {
    if (args[0] === '2d') {
      if (broken === undefined) {
        broken = false;
        try {
          const canvas = document.createElement('canvas');
          canvas.width = canvas.height = 200;
          const ctx = getContext.call(canvas, '2d');
          if (ctx) {
            ctx.beginPath();
            ctx.arc(100, 100, 80, 0, 2 * Math.PI);
            ctx.clip();
            ctx.fillRect(0, 0, 200, 200);
            broken = ctx.getImageData(100, 100, 1, 1).data[3] === 0;
          }
        } catch {}
        if (!broken) proto.getContext = getContext;
      }
      if (broken) args[1] = { ...args[1], willReadFrequently: true };
    }
    return getContext.apply(this, args);
  };
})();
