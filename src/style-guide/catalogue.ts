export const groups = ['Foundations', 'Controls', 'Feedback', 'Cockpit'] as const;

// Catalogue order also determines the order of previews in the gallery.
export const stories = [
  {
    id: 'buttons', group: 'Controls', title: 'Buttons', icon: 'mouse',
    parts: ['Button', 'Icon'],
    description: 'Use one primary action per group. Use danger for destructive actions and compact buttons in dense toolbars.',
  },
  {
    id: 'inputs', group: 'Cockpit', title: 'Controller inputs', icon: 'gamepad',
    parts: ['Axis', 'Hat', 'Frame', 'DebugControllerControls', 'SystemControllerInputs'],
    description: 'Drag an axis, hold a button or choose a direction to compare editable controls with their live readouts.',
  },
  {
    id: 'illustrations', group: 'Foundations', title: 'Device illustrations', icon: 'wheel',
    parts: ['DeviceIllustration'],
    description: 'Use the full illustration on a device page and the compact version in an inventory card.',
  },
  {
    id: 'switches', group: 'Controls', title: 'Switches', icon: 'sliders',
    parts: ['Switch', '.preference-row'],
    description: 'Use a switch for a setting that changes immediately. Keep its label stable when the value changes.',
  },
  {
    id: 'filters', group: 'Controls', title: 'Search & filters', icon: 'search',
    parts: ['FilterPanel', 'SearchField', 'MultiSelectFilter', 'GameListFilters', 'SystemDeviceFilters', 'ActivityFilters', 'GameTagInput'],
    description: 'Combine a text search with independent filter groups. Clearing a group includes all of its options.',
  },
  {
    id: 'status', group: 'Feedback', title: 'Badges & status', icon: 'activity',
    parts: ['GameIntegrationBadge', 'CompanionMessage', '.status-dot', '.quiet-tag', '.source-number-badge'],
    description: 'Pair each color with a label. Hover or focus a message icon for connection details.',
  },
  {
    id: 'colors', group: 'Foundations', title: 'Colors', icon: 'grid',
    parts: ['app.css'],
    description: 'Use a color by its role. Switch themes to see the values Cockpit supplies in each mode.',
  },
  {
    id: 'type', group: 'Foundations', title: 'Type & spacing', icon: 'text',
    parts: ['ui-tokens.css'],
    description: 'Use the shared type scale for hierarchy and the spacing tokens for consistent panel and input sizes.',
  },
  {
    id: 'icons', group: 'Foundations', title: 'Icons', icon: 'group',
    parts: ['Icon'],
    description: 'Choose a glyph to copy its name. Give the enclosing control an accessible label when the icon stands alone.',
  },
  {
    id: 'fields', group: 'Controls', title: 'Form fields', icon: 'pencil',
    parts: ['ProfileValueEditor', 'GameInstallationSelect', '.text-input', '.field-label', 'select', 'range', 'file input'],
    description: 'Label controls directly. Use a typed value editor when a profile defines the range, units or available choices.',
  },
  {
    id: 'notifications', group: 'Feedback', title: 'Notifications', icon: 'alert',
    parts: ['Notification', 'Notifications', 'Notice', '.notice', '.reconnect-notice'],
    description: 'Use a toast for short-lived feedback. Keep instructions visible in a notice until the issue is resolved.',
  },
  {
    id: 'dialogs', group: 'Feedback', title: 'Tags & dialogs', icon: 'rectangle',
    parts: ['GameTagInput', 'GameTagsDialog', 'showDialog', '.dialog-actions'],
    description: 'Edit tags inline or open the manager to rename and delete them. Changes stay in this example.',
  },
  {
    id: 'navigation', group: 'Cockpit', title: 'Navigation & panels', icon: 'layout',
    parts: ['PageHeader', 'Button', '.breadcrumb', '.inspector-tabs', '.panel', '.empty-state'],
    description: 'Give each page one title, group related settings in panels and use tabs for alternate views of the same item.',
  },
  {
    id: 'ports', group: 'Cockpit', title: 'Profile ports', icon: 'link',
    parts: ['ProfilePortCombobox', 'ProfilePortTile', 'ProfilePortPager', 'ControlConnectionBadge'],
    description: 'Use the picker to assign a port. Use tiles, pagination and connection indicators to inspect a routing table.',
  },
  {
    id: 'actions', group: 'Cockpit', title: 'Device actions', icon: 'zap',
    parts: ['ActionControl', 'RuntimeEditor'],
    description: 'Compare a persistent device output with a one-shot command. Both run against a simulated device.',
  },
  {
    id: 'canvas', group: 'Cockpit', title: 'Canvas controls', icon: 'fit',
    parts: ['CanvasViewControls', 'Button', '.transform-chip'],
    description: 'Fit all nodes, adjust zoom or arrange a graph. Keep view controls available when editing is disabled.',
  },
  {
    id: 'widgets', group: 'Cockpit', title: 'Companion widgets', icon: 'panel',
    parts: ['SourcePresentation', 'GenericSceneNode', 'GenericExpression', 'CompiledWidget'],
    description: 'Edit the artwork, try the compiled toggle and test expressions with simulated readings.',
  },
  {
    id: 'runtime', group: 'Cockpit', title: 'Runtime controls', icon: 'play',
    parts: ['ProfileRuntimeControls', 'GameProcessMonitor'],
    description: 'Activate a sample profile and try game detection. Both controls use simulated state and stay disconnected from the host.',
  },
  {
    id: 'assistant', group: 'Cockpit', title: 'Assistant', icon: 'wand',
    parts: ['AssistantMarkdown', 'AssistantToolCalls', 'AssistantComposer'],
    description: 'Inspect a formatted reply, expand its tool calls and try the composer with a simulated response.',
  },
] as const;

export type Story = typeof stories[number];

export function matchingStories(query: string) {
  const words = query.toLowerCase().trim().split(/\s+/);
  return stories.filter(story => {
    const text = [story.title, story.group, ...story.parts].join(' ').toLowerCase();
    return words.every(word => text.includes(word));
  });
}
