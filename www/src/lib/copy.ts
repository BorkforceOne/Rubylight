/** What a "Copy" button does with the code beside it: afterwards it says for a moment what stands in its data-done. */
export async function copy(button: HTMLButtonElement, code: Element, text = code.textContent ?? ''): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
  } catch {
    // no clipboard here: mark the text instead, so it can be copied by hand
    getSelection()?.selectAllChildren(code)
    return
  }
  const label = button.querySelector('span') ?? button
  const before = label.textContent
  const done = button.dataset['done'] ?? ''
  if (before === done) return
  label.textContent = done
  setTimeout(() => (label.textContent = before), 1600)
}
