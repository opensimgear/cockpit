import { compileWidget, createToggleSource } from '@opensimgear/widget-compiler';
import { createCompiledPanel } from '@opensimgear/widget-runtime/panel';

export async function togglePanel() {
  const bundle = await compileWidget(createToggleSource(), { motion: false, audio: false });
  return createCompiledPanel({
    id: 'panel', title: 'Toggle panel', viewports: [{ pageId: 'page', title: 'Page', width: 480, height: 320 }],
  }, [{
    id: 'toggle-instance', pageId: 'page', label: 'Toggle', bounds: { x: 0, y: 0, width: 0.5, height: 0.45 }, bundle,
  }]);
}
