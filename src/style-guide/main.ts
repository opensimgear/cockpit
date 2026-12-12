import { mount } from 'svelte';
import '../app.css';
import './guide.css';
import StyleGuide from './StyleGuide.svelte';

mount(StyleGuide, { target: document.getElementById('app')! });
