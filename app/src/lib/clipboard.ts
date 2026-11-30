import { attempt } from './toast.svelte';

/**
 * A left press on nothing in particular: not a row, a control, a scrollbar, a
 * menu or a dialog. Lists drop their selection on it.
 */
export function onEmptySpace(event: PointerEvent) {
  const target = event.target;
  if (event.button !== 0 || !(target instanceof HTMLElement)) return false;
  const scrollbar = event.offsetX > target.clientWidth || event.offsetY > target.clientHeight;
  return (
    !(scrollbar && target.scrollHeight > target.clientHeight) &&
    !target.closest('tbody tr, thead, button, input, select, label, [role=menu], .backdrop, .toast')
  );
}

/** The pane the shortcuts act on: the one last clicked. */
export const pane: { last: 'results' | 'list' | '' } = { last: '' };

/** The text last copied together with its rows, so Ctrl+V can add them again. */
export const copied = { text: '' };

const normal = (text: string) => text.replace(/\r/g, '').replace(/\n+$/, '');
export const lines = (text: string) => normal(text).split('\n');
export const isCopiedRows = (text: string) => copied.text !== '' && normal(text) === copied.text;

/** True when the keyboard belongs to a text box or an open dialog. */
export function elsewhere(event: Event) {
  const target = event.target;
  return (
    !!document.querySelector('[role=dialog]') ||
    (target instanceof Element && !!target.closest('textarea, select, input:not([type=checkbox])'))
  );
}

/**
 * Puts values on the clipboard and has the backend remember the rows. Pass the
 * `copy` event when there is one; menus have none.
 */
export function copyRows(values: string[], keep: () => Promise<unknown>, event?: ClipboardEvent) {
  const text = values.join('\n');
  copied.text = normal(text);
  attempt(keep);
  if (event) {
    event.preventDefault();
    event.clipboardData?.setData('text/plain', text);
  } else {
    attempt(() => navigator.clipboard.writeText(text));
  }
}

/** Plain text only, such as addresses. */
export function copyText(values: string[]) {
  copied.text = '';
  attempt(() => navigator.clipboard.writeText(values.join('\n')));
}
