/** Mount a native modal and release its focus trap when its owner unmounts. */
export function showDialog(node: HTMLDialogElement) {
  if (!node.open) node.showModal();
  node.querySelector<HTMLElement>('[data-dialog-focus]')?.focus();
  return () => node.close();
}
