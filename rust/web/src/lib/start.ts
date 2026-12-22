// Every page starts here: first its language, then its modules, so a text in a constant is translated too.
import files from 'virtual:languages';
import { loadLanguage } from './i18n';

export async function start(page: () => Promise<unknown>): Promise<void> {
  await loadLanguage(files);
  await page();
}
