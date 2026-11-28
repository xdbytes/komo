import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './index.css';
import { RouterApp } from './RouterApp';

// 注：Service Worker 仅在桌面暗房（App.tsx）中按需注册，确保静态 SEO 页与手机端零 `.wasm` 下载（D-42 1A）。
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <RouterApp />
  </StrictMode>,
);
