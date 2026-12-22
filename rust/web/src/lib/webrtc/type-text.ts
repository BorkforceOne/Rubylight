// Text typed or pasted on the page, for a phone or TV browser that has no keyboard for the PC: it
// goes as the `input` channel's `text` messages, and the keys in it as keys. Pure but for the
// timer, so BrowserPlay.test.mjs tests it in Node.
import { keyMessage, type InputMessage } from './input';

/** The host refuses a longer `text` (MAX_TEXT_CHARS in rust/core/session/src/webrtc/input.rs). */
export const MAX_TEXT_CHARS = 32;
/** What the field takes at once. */
export const MAX_TYPED_CHARS = 4000;
/** Messages sent together, and the pause before the next ones: a guest may have 256 waiting on the host. */
const BATCH = 16;
const BATCH_MS = 20;

const press = (code: string): InputMessage[] => [keyMessage(code, true)!, keyMessage(code, false)!];

/** `text` as input messages: new lines and tabs are key presses, other control characters are left out. */
export function textMessages(text: string): InputMessage[] {
  const out: InputMessage[] = [];
  let run: string[] = [];
  const flush = () => {
    if (run.length) out.push({ v: 1, type: 'text', text: run.join('') });
    run = [];
  };
  // By code point, so that no emoji is cut in two.
  for (const char of text.replace(/\r\n?/g, '\n')) {
    if (char === '\n' || char === '\t') {
      flush();
      out.push(...press(char === '\n' ? 'Enter' : 'Tab'));
    } else if (!/\p{Cc}/u.test(char)) {
      run.push(char);
      if (run.length === MAX_TEXT_CHARS) flush();
    }
  }
  flush();
  return out;
}

/** Sends typed text and keys in order, a long text in small parts. */
export class TextQueue {
  private waiting: InputMessage[] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private send: (message: InputMessage) => void) {}

  text(text: string) {
    this.add(textMessages(text));
  }

  key(code: string) {
    this.add(press(code));
  }

  private add(messages: InputMessage[]) {
    this.waiting.push(...messages);
    if (this.timer === undefined) this.flush();
  }

  private readonly flush = () => {
    this.timer = undefined;
    for (const message of this.waiting.splice(0, BATCH)) this.send(message);
    if (this.waiting.length) this.timer = setTimeout(this.flush, BATCH_MS);
  };
}
