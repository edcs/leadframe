// SPDX-License-Identifier: GPL-3.0-or-later
import { mount } from 'svelte';

import './app.css';
import App from './App.svelte';

const saved = localStorage.getItem('leadframe-theme');
document.documentElement.dataset.theme = saved === 'light' ? 'light' : 'dark';

mount(App, { target: document.getElementById('app')! });
