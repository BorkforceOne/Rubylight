// Standalone Browser Workstation entry point (/work/): built by vite.work.config.ts
// into dist/work. Carries nothing of the admin console, /play/ or /guest/.
import { mount } from 'svelte';
import '../styles/fonts.css';
import '../styles/tokens.css';
import '../styles/base.css';
import '../styles/forms.css';
import Work from './Work.svelte';
import WorkUnavailable from './WorkUnavailable.svelte';
import { macHost } from '../lib/platform';

const target = document.getElementById('app');
if (!target) throw new Error('missing #app');
export default mount(macHost ? WorkUnavailable : Work, { target });
