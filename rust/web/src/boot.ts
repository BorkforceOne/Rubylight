// The console's entry: its language first, then the page.
import { start } from './lib/start';

void start(() => import('./main'));
