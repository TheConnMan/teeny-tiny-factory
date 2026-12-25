import { init } from './state.js';
import './inbox.js';
import './detail.js';
import './admin.js';

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
