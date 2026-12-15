(function() {
  const FONT_URL_RE = /^https?:\/\/(?:127\.0\.0\.1|localhost):(?:44950|18412)(\/figma\/.*)$/i;

  function extractUrl(input) {
    if (typeof input === 'string') return input;
    if (input instanceof URL) return input.href;
    if (input && typeof input.url === 'string') return input.url;
    return null;
  }

  function b64ToBytes(b64) {
    const bin = atob(b64);
    const len = bin.length;
    const out = new Uint8Array(len);
    for (let i = 0; i < len; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  function callNative(url) {
    return window.webkit.messageHandlers.figmentFonts.postMessage(url);
  }

  const origFetch = window.fetch.bind(window);
  window.fetch = function(input, init) {
    const url = extractUrl(input);
    if (url && FONT_URL_RE.test(url)) {
      return callNative(url).then(function(res) {
        const body = res.isBase64 ? b64ToBytes(res.body) : res.body;
        return new Response(body, {
          status: res.status || 200,
          headers: { 'Content-Type': res.contentType || 'application/octet-stream' },
        });
      });
    }
    return origFetch(input, init);
  };

  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  const origGetHeader = XMLHttpRequest.prototype.getResponseHeader;

  XMLHttpRequest.prototype.open = function(method, url) {
    const strUrl = extractUrl(url);
    if (strUrl && FONT_URL_RE.test(strUrl)) {
      this.__figmentFontUrl = strUrl;
      this.__figmentContentType = 'application/octet-stream';
      return;
    }
    this.__figmentFontUrl = null;
    return origOpen.apply(this, arguments);
  };

  // The bridged XHR is never really opened, so the native setRequestHeader would throw InvalidStateError.
  const origSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function() {
    if (this.__figmentFontUrl) return;
    return origSetHeader.apply(this, arguments);
  };

  XMLHttpRequest.prototype.getAllResponseHeaders = (function(orig) {
    return function() {
      if (this.__figmentFontUrl) return 'content-type: ' + this.__figmentContentType + '\r\n';
      return orig.apply(this, arguments);
    };
  })(XMLHttpRequest.prototype.getAllResponseHeaders);

  XMLHttpRequest.prototype.getResponseHeader = function(name) {
    if (this.__figmentFontUrl && name && name.toLowerCase() === 'content-type') {
      return this.__figmentContentType;
    }
    return origGetHeader.apply(this, arguments);
  };

  XMLHttpRequest.prototype.send = function() {
    if (!this.__figmentFontUrl) {
      return origSend.apply(this, arguments);
    }
    const xhr = this;
    const url = this.__figmentFontUrl;
    callNative(url).then(function(res) {
      const status = res.status || 200;
      xhr.__figmentContentType = res.contentType || 'application/octet-stream';
      const bytes = res.isBase64 ? b64ToBytes(res.body) : null;
      const text = res.isBase64 ? '' : (res.body || '');
      let responseVal = text;
      if (xhr.responseType === 'arraybuffer') {
        responseVal = bytes ? bytes.buffer : new TextEncoder().encode(text).buffer;
      } else if (xhr.responseType === 'blob') {
        responseVal = new Blob([bytes || text], { type: xhr.__figmentContentType });
      } else if (xhr.responseType === 'json') {
        try { responseVal = JSON.parse(text); } catch (e) { responseVal = null; }
      }
      Object.defineProperty(xhr, 'status', { value: status, configurable: true });
      Object.defineProperty(xhr, 'statusText', { value: status === 200 ? 'OK' : 'Error', configurable: true });
      Object.defineProperty(xhr, 'readyState', { value: 4, configurable: true });
      Object.defineProperty(xhr, 'responseURL', { value: url, configurable: true });
      Object.defineProperty(xhr, 'response', { value: responseVal, configurable: true });
      if (!xhr.responseType || xhr.responseType === 'text') {
        Object.defineProperty(xhr, 'responseText', { value: text, configurable: true });
      }
      xhr.dispatchEvent(new Event('readystatechange'));
      xhr.dispatchEvent(new ProgressEvent('load'));
      xhr.dispatchEvent(new ProgressEvent('loadend'));
    }).catch(function() {
      Object.defineProperty(xhr, 'status', { value: 0, configurable: true });
      Object.defineProperty(xhr, 'readyState', { value: 4, configurable: true });
      xhr.dispatchEvent(new Event('readystatechange'));
      xhr.dispatchEvent(new ProgressEvent('error'));
      xhr.dispatchEvent(new ProgressEvent('loadend'));
    });
  };
})();
