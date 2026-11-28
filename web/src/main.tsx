import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './index.css';
import { I18nProvider } from './i18n';
import { App } from './App';

// 仅在生产构建注册轻量自托管 Service Worker，绝不影响 vite dev 热更新（WEB-06）
if (import.meta.env.PROD && 'serviceWorker' in navigator) {
  const registerSw = () => {
    const swUrl = new URL('sw.js', new URL(import.meta.env.BASE_URL, window.location.origin)).href;
    navigator.serviceWorker.register(swUrl).catch((err) => {
      console.warn('[Spektrum] Service Worker 注册失败：', err);
    });
  };
  if (document.readyState === 'complete') {
    registerSw();
  } else {
    window.addEventListener('load', registerSw, { once: true });
  }
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <I18nProvider>
      <App />
    </I18nProvider>
  </StrictMode>,
);
