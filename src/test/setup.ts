if (typeof document !== 'undefined') {
  const { configure } = await import('@testing-library/react');
  configure({ asyncUtilTimeout: 4_000 });
}

if (typeof HTMLCanvasElement !== 'undefined') {
  const noop = () => {};
  const stubCtx = {
    scale: noop,
    clearRect: noop,
    save: noop,
    restore: noop,
    beginPath: noop,
    closePath: noop,
    arc: noop,
    translate: noop,
    rotate: noop,
    moveTo: noop,
    lineTo: noop,
    fill: noop,
    fillStyle: '',
  };
  Object.defineProperty(HTMLCanvasElement.prototype, 'getContext', {
    configurable: true,
    value: () => stubCtx,
  });
}

export {};
