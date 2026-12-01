---
name: front-design
description: Design and implement Vue admin and personal console UI in this repository with the established minimal light black-white-gray visual system, shared Tailwind/reka-ui components, unified toolbar/card/drawer patterns, and mobile-first responsive behavior. Use when creating or updating dashboard pages, CRUD screens, tables, forms, dialogs, drawers, navigation, layout shells, or responsive adaptations in `front`.
---

# Frontend Design Skill

为本仓库 `front` 下的管理后台（`/app/admin/*`）与个人控制台（`/app/account/*`）提供统一、克制、可直接落地的视觉与交互规范。配合 [docs/frontend-console-conventions.md](../../../docs/frontend-console-conventions.md) 使用。

## 1. 设计原则

- **视觉风格**：极简、亮色、黑白灰为主，不引入高饱和品牌色、渐变、发光、玻璃拟态或重阴影。
- **移动优先**：先保证 `390px` 移动端单列可读与零横向溢出，再向 `md` / `lg` 桌面端增强为表格、双栏或单行工具条。
- **克制信息展示**：只展示完成当前任务所需的信息；空值、内部 ID、重复时间戳与无助于决策的字段默认不展示；仅当零值本身具有业务含义时展示零。
- **说明收纳**：非必要提示直接删除；必要说明统一通过 `HelpHint`（`Tooltip` / `Popover`）就近放在对应标签或区块标题旁，不直接堆砌大段静态说明文字，不依赖浏览器原生 `title` 承载主要信息。
- **高效直达**：实体名称（渠道、模型、费率卡、用户、用户组等）默认可一键点击打开详情或编辑抽屉；提供合理默认值，减少跳转与重复确认。

## 2. 技术栈与组件强制约束

- **技术栈**：Vue 3、TypeScript、Vue Router、Pinia、Tailwind CSS v4、`reka-ui`、`lucide-vue-next`、`echarts` / `vue-echarts`。
- **目录职责**：
  - 业务页面与页面私有组件/状态：`front/src/pages/<feature>/`
  - 共享布局：`front/src/layouts/`（`ConsoleShell.vue`、`DefaultLayout.vue`、`AccountLayout.vue`）
  - 跨页共享业务组件：`front/src/components/`（通过 props/events 通信，不直接调用管理 API）
  - 原子 UI 组件：`front/src/components/ui/`
  - 领域服务与 DTO：`front/src/services/`、`front/src/services/types/`（Pinia 仅存放跨页共享状态）
- **强制复用 UI 原语**：凡是 `front/src/components/ui` 已提供的控件（`Button`、`Input`、`Textarea`、`Select`、`Combobox`、`Checkbox`、`Switch`、`RadioGroup`、`Badge`、`Tabs`、`Table`、`Pagination`、`Dialog`、`AlertDialog`、`Drawer`、`Sheet`、`Popover`、`DropdownMenu`、`Tooltip`、`Collapsible`、`Skeleton`、`Calendar`），**严禁**使用原生 `<button>`、`<input>`、`<select>`、`<input type="checkbox">`、`<table>` 或手写弹层替代。
- **枚举与代码映射**：所有业务枚举、状态、Meter、协议、角色必须通过 i18n 集中映射显示名称，严禁回退暴露原始枚举 key。新增文案必须同步维护 `front/src/i18n/locales/en/messages.json` 与 `zh/messages.json`。

## 3. 视觉系统与表面层级

### 3.1 色彩与语义色

```txt
页面画布: bg-gray-50 / bg-gray-50/70
独立区块/卡片/表格/弹层: bg-white
表头/轻量面板底色: bg-gray-50/80 或 bg-gray-50/50
主文字: text-gray-900
正文文字: text-gray-700 / text-gray-600
辅助/标签文字: text-gray-500 / text-gray-400
容器边框: border-gray-200/80
内部分隔线: border-gray-100 / divide-gray-100
```

- **禁止**大面积彩色背景。仅在语义状态徽章、错误提示、负余额或危险操作中使用克制的红/绿/琥珀点缀。
- **状态圆点徽章（标准模式）**：统一使用 `Badge` + `gap-1.5 font-medium` 与 `span.h-1.5.w-1.5.shrink-0.rounded-full`：
  - 启用 / 生效 / 成功 / 已登录：`border-emerald-200 bg-emerald-50 text-emerald-700` + `bg-emerald-500`
  - 计划中 / 待生效 / 部分成功 / 未开启提醒：`border-amber-200 bg-amber-50 text-amber-800` + `bg-amber-500`
  - 失败 / 已取消 / 异常：`border-red-200 bg-red-50 text-red-700` + `bg-red-500`
  - 禁用 / 历史 / 未配置：`border-gray-200 bg-gray-100 text-gray-500` + `bg-gray-400`
- **强调/主标记徽章**：如 Administrator、默认组标记使用 `border-gray-900/15 bg-gray-900 text-white`；次级属性/场景/币种使用 `variant="outline" class="border-gray-200/80 bg-gray-50/80 text-gray-700"`。

### 3.2 卡片边界与嵌套约束

- **独立功能区**：筛选栏、表格容器、KPI 指标条、详情页各业务区块、设置页各配置区块统一使用 `rounded-xl border border-gray-200/80 bg-white`（登录、初始化、403/404 居中独立状态卡使用 `rounded-2xl border border-gray-200/80 bg-white shadow-xs`）。
- **区块内部**：优先使用留白、`border-t border-gray-100`、`divide-y divide-gray-100` 或轻量指标块（`rounded-lg border border-gray-100 bg-gray-50/50 px-3 py-2.5`）。
- **禁止双层卡片嵌套**：同时支持独立展示与嵌入展示的区块组件（如 `UserGroupMembershipSection`、`UserGroupPage`），应提供 `embedded?: boolean` 属性，在嵌入态下去除重复外框与多余内边距，改为 `border-t border-gray-100 pt-4`。

### 3.3 排版与数字格式

- 区块标题：`text-sm font-semibold text-gray-900`（页面内主实体名可用 `text-base font-semibold tracking-tight text-gray-900`）
- 表单/筛选标签：`text-xs font-medium text-gray-500`（表单项内也可用 `text-xs text-gray-700`）
- 表头：`text-xs font-medium text-gray-500`（**避免**对含 IANA 时区名如 `America/Los_Angeles` 或大小写敏感标识的表头使用 CSS `uppercase`）
- 技术值、时间、ID、掩码、数字与金额：`font-mono tabular-nums`
- 金额与数字精度：
  - 金额必须携带币种，严禁跨币种直接相加，后端 picos 字符串必须经 `BigInt` 或现有 `exactAmounts.ts` 工具格式化，禁止转为 JS `number` 计算。
  - 负余额使用 `isNegativePicoAmountString` 显式标红（`text-red-600`）。
  - 单笔 Token 展示完整整数；聚合 Token 使用 K/M/B/T 三位精度；单笔金额保留原始精度，余额与累计金额固定三位；耗时统一秒，TPS 统一 `tok/s`。
  - 在紧凑摘要区避免重复展示默认计价单位（如 Token 计价默认的「每 1,000,000 Tokens」）。

## 4. 布局、导航与顶部工具栏

### 4.1 共享框架与唯一主滚动区

- 所有常规页面运行在共享 `ConsoleShell`（桌面端固定可折叠侧栏 + 右侧固定顶栏 + 右侧独立滚动内容区；移动端顶栏 + 抽屉导航）中，页面主体复用 `CrudPageLayout` 或 `.app-page` + `.app-page-shell`（窄页用 `.app-page-shell--narrow`），**严禁**手写 `p-6` 或制造第二个页面级滚动容器。
- 顶栏固定显示单一页面标题（左侧）与用户头像菜单（右侧）；语言切换、设置与退出登录收纳在头像菜单中，页面及筛选区不放独立「刷新」按钮（仅系统设置等非业务列表区按需保留）。
- 后台切换入口吸底固定在侧栏底部（普通用户不显示）。
- 全屏居中页（如 `ForbiddenPage` 在壳层内）使用 `min-h-full py-12`，避免使用 `min-h-dvh` 导致壳层内出现无意义滚动条。

### 4.2 同域聚合导航与单行紧凑 Tab 工具栏

- 同域管理页面在左侧导航栏**只保留一个入口**，页内通过顶部紧凑分段 Tab 切换（参考 `CatalogViewTabs.vue`、`PricingTabs.vue`、`UserManagementTabs.vue`）：
  - 渠道管理：渠道 / 模型库 / 逻辑模型
  - 定价治理：费率卡 / 费率日历 / 价格调整
  - 用户管理（单一路径 `/app/admin/user`，`?tab=groups` 切换）：用户 / 用户组（`manager` 仅见「用户组」且严禁触发通用用户接口）
- **单行紧凑工具栏（必须遵循）**：Tab 组件内置 `#actions` 插槽，外层采用 `flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between`，将左侧分段 Tab 与右侧主操作按钮置于**同一水平行**，消除 `#navigation` 与 `#actions` 换行堆叠造成的高度浪费：
  - `TabsList`：`h-auto w-full justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start`（必须加 `sm:w-auto sm:self-start` 防止在 flex-col 下被拉满整行）
  - `TabsTrigger`：`h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3`（桌面端配 `hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block` 图标，移动端隐藏图标确保单行不换行）

## 5. 筛选、表格、详情与加载规范

### 5.1 筛选区

- 外层统一使用 `rounded-xl border border-gray-200/80 bg-white p-3`。
- 多个下拉筛选并排时**必须显示可见标签**（`mb-1 block text-xs font-medium text-gray-500`），避免出现多个语义不明的「全部」下拉框。
- 搜索输入框左侧带 `Search` 图标，底色 `bg-gray-50/50 focus-visible:bg-white`，非空时右侧展示一键清空 `X` 按钮（带 `:aria-label`）。
- 离散筛选（下拉、状态、枚举、关联实体）选择后即时生效；文本、数值、时间区间保留草稿，由回车或显式「应用/搜索」按钮提交，两者状态分离。高频条件平铺，低频条件收纳进 `Popover`（「更多筛选」）。

### 5.2 列表与表格

- 列表页使用 `CrudPageLayout` 的 `state-mode="inline"` + `page-class="app-page--fill"` + `shell-class="app-page-shell--fill"` + `content-class="app-section--fill"`，保证切换筛选/翻页时工具栏和筛选区保持不动。
- **响应式双形态**：
  - 桌面端（`hidden md:block`）：外层 `app-table-region overflow-hidden rounded-xl border border-gray-200/80 bg-white`，内部 `<Table scroll>` + `<TableHeader sticky>`，表头行 `border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80`，数据行 `border-b border-gray-100 transition-colors hover:bg-gray-50/70`。
  - 移动端（`md:hidden`）：卡片列表 `grid grid-cols-1 gap-3`，每张卡片 `rounded-xl border border-gray-200/80 bg-white p-4`，顶部左名称右状态圆点，中间关键元数据，底部 `border-t border-gray-100 pt-3` 放次级信息与操作按钮（注意长时间戳单独成行避免 `390px` 下截断）。
- 表格操作列右对齐，最多直接暴露 1–2 个高频文字按钮，其余收入 `DropdownMenu`。

### 5.3 加载态、空态与按需加载

- **首次加载骨架屏（替代裸转圈）**：使用 `isInitialLoading = loading && !hasLoaded`，渲染与真实表格列或卡片结构对齐的 `Skeleton`。
- **二次加载零闪烁**：筛选、翻页、切换时间窗口时保留当前内容，仅对数据容器施加 `opacity-60 transition-opacity`，**严禁**整页清空或高度跳变。
- **空状态**：统一虚线白底容器 `flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-16 text-center`，配 `h-9 w-9 stroke-1 text-gray-400` 图标与 `text-sm font-medium text-gray-600` 文案，有筛选时附带「重置筛选」按钮。
- **大体积内容按需展开**：如原始请求/响应 Payload 等可能极大的内容，不随点击列表行自动拉取，须通过显式按钮或二次操作触发，并缓存已展开结果，避免重复加载。

### 5.4 详情页与多区块信息页

- 顶部使用简洁身份与关键指标摘要卡（仅合并强关联信息，避免强行拼接无关字段）。
- 区块较多且均需快速触达时，桌面端优先采用 `grid-cols-1 items-start gap-4 lg:grid-cols-12`（如 `7:5` 双栏 Bento 布局），而非单列超长滚动；仅当各子域明显独立且高度超过两屏时引入二级 `Tabs`。
- 同类指标（如延迟均值与 P95/P99 分位）聚合在同一指标位展示，外层展示主指标，通过 hover / focus / click 查看分位明细。

## 6. 弹层与抽屉（Dialog / Drawer / Sheet）规范

- **选型**：
  - `Dialog`：危险确认、少量字段表单、独立模拟器（`max-w-lg` 至 `max-w-3xl`）。
  - `Drawer` / `Sheet`：实体详情查看、子实体创建/编辑、复杂规则表单。桌面端从右侧滑出（`direction="right"` / `side="right"`），移动端从底部滑出（`direction="bottom"` / `side="bottom"`）。
- **`vaul-vue` `Drawer` 防误滑与自由复制（强制）**：
  - 必须设置 `:handle-only="true"`（防止内容区横向/纵向滑动误收起抽屉）。
  - `<DrawerContent>` 必须添加 `data-vaul-no-drag` 与 `select-text!`（覆盖 `vaul-vue` 默认注入的 `user-select: none`，确保用户可自由选中复制任意文本）。
  - 头部必须提供显式右上角关闭 `X` 按钮（带 `:aria-label="$t('common.close')"`）。
- **固定头尾三段滚动**：内容较长的 `Dialog` / `Drawer` / `Sheet` 必须采用：
  - 外层：`flex max-h-[85vh] flex-col gap-0 overflow-hidden p-0`（Drawer 用 `max-h-[90dvh] md:max-h-dvh`）
  - 头部：`shrink-0 border-b border-gray-200 px-4 py-4 sm:px-6`
  - 正文：`min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6`
  - 底部：`shrink-0 flex-row justify-end gap-2 border-t border-gray-100 bg-white px-4 py-3 sm:px-6 [padding-bottom:max(0.75rem,env(safe-area-inset-bottom))]`
- **不透明背景**：弹层容器背景必须为 100% 不透明色（如 `bg-white`、`bg-gray-50`），**禁止**使用 `bg-gray-50/50` 等半透明类导致底层遮罩透出。
- **层级管理**：严格遵循 `front/src/components/ui/dialog/layers.ts`，抽屉内再打开对话框必须传 `layer="nested"`。

## 7. 图表与状态安全约束

- **ECharts**：动态更新选项时，`replaceMerge` 仅传入合法的 ECharts 组件主类型（如 `['series', 'xAxis', 'yAxis']`），严禁将 `color` 等非组件键传入 `replaceMerge`。
- **账号切换与权限隔离**：使用 `AbortController` 与 `currentAccountGeneration()` / `onAccountScopeChange` 拦截过期响应并在切换账号或离开路由时清理敏感数据与表单草稿。
- **单元测试兼容性**：部分节点测试会直接编译执行核心页面（如 `UserDetailPage.vue`）的 `<script setup>`，修改此类页面时不要在顶层 `setup()` 中无保护调用测试未 mock 的浏览器专属 composable（如 `useMediaQuery`），可在 `onMounted` 中安全检测 `window.matchMedia`。

## 8. 交付与验证清单

完成页面新建或重构后，按顺序执行验证：

1. `npm --prefix front run i18n:check`（0 warnings，中英文 key 与术语一致）
2. `npm --prefix front test`（全量前端单元与合同测试通过）
3. `npm --prefix front run build`（`vue-tsc -b && vite build` 零错误）
4. `npm --prefix front run security:check`（CSP 与静态资产安全检查通过）
5. 真实浏览器验证（相关 `front/tests/browser/flows/*.mjs` 及桌面 `1440×1000` / 移动端 `390×844` 渲染抽检）：
   - 零控制台报错、零未捕获异常、零页面横向溢出（`scrollWidth <= clientWidth + 1`）
   - 抽屉验证 `data-vaul-no-drag` 与 `user-select: text`，弹窗底部按钮无裁切、弹层背景不透灰
   - 切换筛选/翻页无闪烁，受限角色无越权导航或越权 API 请求

## 9. 禁止事项

1. 禁止使用重阴影、渐变、大面积彩色底色或新增高饱和品牌色体系。
2. 禁止硬编码界面文案，必须同步写入中英文 i18n 文件。
3. 禁止绕过 `components/ui` 原语手写原生 `<button>`、`<input>`、`<select>`、`<input type="checkbox">`、`<table>` 或自制弹层。
4. 禁止在 `Drawer` 中省略 `:handle-only="true"`、`data-vaul-no-drag`、`select-text!` 或显式关闭按钮。
5. 禁止给 `Dialog` / `Drawer` / `Sheet` 面板容器设置半透明背景色。
6. 禁止二次加载（筛选/翻页）时清空已渲染内容导致列表闪烁或高度跳变。
7. 禁止在页面顶部将分段 Tab 与主操作按钮强行拆为两行浪费纵向空间。
8. 禁止双层嵌套卡片边框，禁止堆砌无关内部 ID、空值或重复时间戳。
9. 禁止在页面或筛选区放置独立刷新按钮或重复渲染全局顶栏。
10. 禁止把 `number` 用于金融 picos 金额运算或跨币种直接求和。
