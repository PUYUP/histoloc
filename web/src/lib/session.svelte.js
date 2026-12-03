import { api } from './api.js';

export const PROVIDER = { github: 'GitHub', gitlab: 'GitLab' };

/** Who is signed in, shared by all pages. */
export const session = $state({ loaded: false, user: null, providers: [], submit_needs_login: false });

export async function loadSession() {
  try {
    Object.assign(session, await api.session());
  } catch {
    session.user = null; // reading works without an account
  }
  session.loaded = true;
}

export const profilePath = (u) => `/u/${u.identities[0].provider}/${encodeURIComponent(u.identities[0].login)}`;
export const accountURL = (i) => `https://${i.provider}.com/${encodeURIComponent(i.login)}`;
export const signInURL = (provider, next = '/', link = false) =>
  `/auth/${provider}/login?next=${encodeURIComponent(next)}${link ? '&link=1' : ''}`;
