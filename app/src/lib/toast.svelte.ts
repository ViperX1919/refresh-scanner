export const toast = $state({ message: '' });

let timer: ReturnType<typeof setTimeout> | undefined;

export function showError(error: unknown) {
  toast.message = String(error);
  clearTimeout(timer);
  timer = setTimeout(() => (toast.message = ''), 6000);
}

/** A message that is not an error. */
export const showNote = showError;

/** Runs an action and shows its error, if any. Returns false when it failed. */
export async function attempt(action: () => Promise<unknown>): Promise<boolean> {
  try {
    await action();
    return true;
  } catch (error) {
    showError(error);
    return false;
  }
}
