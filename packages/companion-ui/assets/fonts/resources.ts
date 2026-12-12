// Static URLs let Vite bundle the same pinned font files the Node compiler reads.
export const widgetFontUrls = {
  sans: new URL('./osg-sans.ttf', import.meta.url),
  mono: new URL('./osg-mono.ttf', import.meta.url),
} as const;
