export class PendingDesignerInputs {
  private readonly pending = new WeakSet<EventTarget>();
  private readonly focused: () => EventTarget | null;
  constructor(focused: () => EventTarget | null = () => typeof document === 'undefined' ? null : document.activeElement) {
    this.focused = focused;
  }

  input = (event: Event) => {
    if (event.target) this.pending.add(event.target);
  };

  change = (event: Event) => {
    if (event.target) this.pending.delete(event.target);
  };

  get busy() {
    const active = this.focused();
    return !!active && this.pending.has(active);
  }
}
