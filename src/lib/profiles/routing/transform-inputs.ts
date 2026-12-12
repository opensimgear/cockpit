import { connectionTransformInput } from '../../profile-connection-draft';
import type { ProfileDiscoveredEndpoint, ProfileDiscoveredPort } from '../../profile-discovery';
import type { SignalLane } from '../../profile-signal-overview';
import type { DeepReadonly, ProfileDocument, ProfileEndpoint, ProfilePortContract, ProfileProcessingNode } from '../../profiles';

type Choices = Readonly<Record<string, readonly ProfileDiscoveredPort[]>>;
type Node = DeepReadonly<ProfileProcessingNode>;
type Contract = DeepReadonly<ProfilePortContract>;
type Inputs = Record<string, ProfileDiscoveredEndpoint>;
type RetainedInputs = { from: ProfileDiscoveredEndpoint; transforms: readonly Node[]; inputs?: Inputs };

const variadic = (node: Node) => ['any', 'all', 'priority'].includes(node.operation.kind);

// A discovery refresh can change a display key. Preserve the observed contract
// identity, or use the saved profile port for a locally declared endpoint.
export function currentInputPort(choices: Choices, endpoint: ProfileDiscoveredEndpoint) {
  const ports = choices[endpoint.nodeId] ?? [];
  const { observed, profilePortId } = endpoint.port;
  if (!observed) return ports.find(port => port.profilePortId === profilePortId && !!port.profilePortId);
  return ports.find(port => port.observed?.descriptor.id === observed.descriptor.id
    && port.observed.contractHash === observed.contractHash);
}

export function selectedSource(choices: Choices, key: string): ProfileDiscoveredEndpoint | undefined {
  let selected: string[];
  try { selected = JSON.parse(key); } catch { return; }
  const port = choices[selected[0]]?.find(candidate => candidate.key === selected[1] && candidate.direction === 'output');
  if (port) return { nodeId: selected[0], port };
}

function savedEndpoint(choices: Choices, from: DeepReadonly<ProfileEndpoint>) {
  const port = choices[from.nodeId]?.find(candidate => candidate.profilePortId === from.portId);
  if (port) return { nodeId: from.nodeId, port };
}

function boundSource(
  choices: Choices,
  bindings: DeepReadonly<ProfileDocument['bindings']>,
  nodeId: string,
  portId: string,
) {
  const binding = bindings.find(({ to }) => to.nodeId === nodeId && to.portId === portId);
  if (binding) return savedEndpoint(choices, binding.from);
}

/** Extra controls follow the chain's primary input, which can be a named value port. */
export function transformInputSpecs(transforms: readonly Node[], contract?: Contract) {
  let tail = contract;
  return transforms.flatMap(node => {
    const primary = tail ? connectionTransformInput(node, tail) : node.inputs.find(port => port.id === 'value');
    tail = node.outputs[0]?.contract;
    const extras = node.inputs.filter(port => port.id !== (primary?.id ?? node.inputs[0]?.id));
    const multiple = variadic(node);
    return extras.map((port, index) => ({
      nodeId: node.id, port, nodeName: node.name,
      label: 'Source for ' + node.name + ' ' + port.name,
      key: node.id + '/' + port.id,
      addAfter: multiple && index === extras.length - 1,
      canAdd: node.inputs.length < 8,
      canRemove: multiple && node.inputs.length > 2 && node.inputs.indexOf(port) >= 2,
    }));
  });
}

/** A retained draft owns its empty slots too. Falling back to saved bindings would undo a clear. */
export function laneInputs(
  document: DeepReadonly<ProfileDocument>,
  lane: SignalLane,
  choices: Choices,
  retained?: RetainedInputs,
) {
  const nodes = retained?.transforms ?? lane.transforms.flatMap(id => {
    const node = document.processingNodes.find(item => item.id === id);
    return node ? [node] : [];
  });
  const groups = nodes.filter(variadic);
  const from = retained?.from ?? (lane.sources[0] && savedEndpoint(choices, lane.sources[0]));
  if (!from) return { groups, fields: [] };
  const primary = {
    key: 'primary', primary: true, endpoint: from, nodeId: '', portId: '', portName: '',
    label: 'Filter source signals', canRemove: false,
  };
  const extras = transformInputSpecs(nodes, from.port.contract).map(slot => ({
    key: slot.key, primary: false,
    endpoint: retained ? retained.inputs?.[slot.key] : boundSource(choices, document.bindings, slot.nodeId, slot.port.id),
    nodeId: slot.nodeId, portId: slot.port.id, portName: slot.port.name,
    label: slot.label, canRemove: slot.canRemove,
  }));
  return { groups, fields: [primary, ...extras] };
}

/** Keep only the side inputs used by the revised chain and apply explicit selections last. */
export function revisedInputs(
  transforms: readonly Node[],
  source: Contract,
  bindings: DeepReadonly<ProfileDocument['bindings']>,
  choices: Choices,
  changes: Record<string, ProfileDiscoveredEndpoint | null>,
): Inputs {
  const inputs: Inputs = {};
  let tail = source;
  for (const node of transforms) {
    const primary = connectionTransformInput(node, tail);
    for (const port of node.inputs) {
      if (port.id === primary?.id) continue;
      const endpoint = boundSource(choices, bindings, node.id, port.id);
      if (endpoint) inputs[node.id + '/' + port.id] = endpoint;
    }
    tail = node.outputs[0]?.contract ?? tail;
  }
  for (const [key, endpoint] of Object.entries(changes)) {
    if (endpoint) inputs[key] = endpoint;
    else delete inputs[key];
  }
  return inputs;
}
