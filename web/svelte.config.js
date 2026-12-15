import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

export default {
  preprocess: vitePreprocess(),
  // Components that take `store` are only made once the store exists and never swap it, so
  // reading it once is what they mean.
  onwarn: (warning, handler) => {
    if (warning.code !== 'state_referenced_locally') handler(warning);
  },
};
