/**
 * 独立合规「关于」静态页（`/about/` 与 `/zh/about/`，W4 / SIM-06 / D-27 / 底线 3）：
 * - 零 WebGPU / 零 `.wasm` 加载，手机与桌面端全端自适应；
 * - 禁用 JS 下所有许可声明、rawler LGPL-2.1 原文与 34 款胶片/相纸手册出处完整可读。
 */

import type { AppRoute } from '../routing/routes';
import { AboutContent } from '../components/site/AboutContent';
import { SiteLayout } from '../components/site/SiteLayout';

export function AboutPage({ route }: { route: AppRoute }) {
  return (
    <SiteLayout route={route}>
      <AboutContent />
    </SiteLayout>
  );
}
