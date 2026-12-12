import {nativePage as webView2} from '../../scripts/reactive/cdp.mjs';
import {webKitPage} from '../../scripts/reactive/webkit.mjs';

export {until} from '../../scripts/reactive/cdp.mjs';

// Use the same SDK and native assertions on both desktop backends. Always
// require an explicit loopback WebKit inspector for the Linux fixture.
export function nativePage() {
  const endpoint = process.env.OSG_MCP_WEBKIT_URL;
  return endpoint ? webKitPage(endpoint) : webView2();
}
