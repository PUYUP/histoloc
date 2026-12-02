import adapter from '@sveltejs/adapter-static';

export default {
  kit: {
    // SPA: Go serves index.html for every non-API path
    adapter: adapter({ pages: 'build', assets: 'build', fallback: 'index.html' })
  }
};
