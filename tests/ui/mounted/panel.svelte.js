import { mount, tick } from 'svelte';
import { newDocument, createDesignerHistory, applyDesignerCommand, createWidgetCatalog } from '@opensimgear/companion-designer';
import PanelCanvas from '/packages/companion-ui/src/PanelCanvas.svelte';

export const changes = [];
let feedback = $state.raw({});
let outputs = [];

export function setGates(subject, peer) {
  feedback = Object.fromEntries(outputs.map(({ channelId, id }, index) => [channelId, {
    channelId, outputId: id, status: 'fresh', value: index ? peer : subject,
    provenance: 'game-confirmed', sourceKind: 'simulator', sourceAgeMs: 0,
    receivedAtMs: performance.now(), unit: 'ratio',
  }]));
}

export async function showPanel() {
  const definition = createWidgetCatalog()[0];
  definition.state.enabledPort = 'active';
  let history = createDesignerHistory(newDocument());
  for (let i = 0; i < 2; i++) {
    history = applyDesignerCommand(history, { type: 'add-component', definition });
  }
  const panel = history.present;
  const widgets = panel.presentation.widgets.filter(widget => widget.kind === 'component');
  outputs = widgets.map(widget => panel.ui.feedbackWidgets.find(item => item.id === widget.feedbackIds[0]));
  const controls = widgets.map(widget => widget.controlIds[0]);
  const target = document.querySelector('#fixture');
  let controller;
  mount(PanelCanvas, { target, props: {
    document: panel,
    get feedback() { return feedback; },
    oncontroller: value => { controller = value; },
    onchange: batch => {
      for (const { controlId, value } of batch) {
        const index = controls.indexOf(controlId);
        const disabled = target.querySelectorAll('button[aria-label="ENGINE"]')[index].disabled;
        changes.push({ index, value, disabled });
      }
    },
  } });
  await tick();
  controller.arm();
  await tick();
}
