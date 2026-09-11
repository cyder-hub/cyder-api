---
name: front-design
description: Design and implement Vue admin dashboard UI in this repository with the established minimal light black-white-gray visual system, shared Tailwind/reka-ui components, and mobile-first responsive behavior. Use when creating or updating dashboard pages, CRUD screens, tables, forms, dialogs, navigation, layout shells, or responsive adaptations in `front`, especially for Vue 3 + Tailwind + reka-ui based management interfaces.
---

# Frontend Design Skill

为本仓库 `front` 下的 Vue 管理后台提供统一的视觉和交互规范。目标不是做通用网页，而是做克制、清晰、可维护、适合桌面和移动端的后台界面。

## 1. 设计方向

- 风格：极简、亮色、黑白灰为主，避免花哨装饰。
- 场景：管理后台、CRUD 页面、统计页、配置页、弹窗表单。
- 原则：先保证信息层级、操作可达性、响应式可用性，再谈视觉细节。
- 响应式立场：移动端不是附加补丁，默认按 mobile-first 思考，再向上增强桌面布局。
- 信息取舍：只展示管理员完成当前任务所需的信息。不要因为接口返回了字段就全部呈现；空值、重复事实、内部 ID、版本号和无助于决策的统计默认不展示。
- 说明收敛：页面不放无意义的描述、提示和大段说明。确有帮助的补充信息用 `Tooltip`、`Popover` 或帮助图标按需展示。
- 操作效率：交互应提供合理默认值，减少页面跳转、重复确认和不必要输入，使常见任务可以一次完成。

## 2. 技术与组件约束

### 2.1 基础技术栈

- 框架：`vue` 3、`vue-router`、`pinia`
- 样式：`tailwindcss` v4、`tailwind-merge`、`clsx`
- UI primitive：`reka-ui`
- 图标：`lucide-vue-next`
- 图表：`echarts`、`vue-echarts`

### 2.2 组件目录

- 业务页面：`front/src/pages`
- 布局：`front/src/layouts`
- 全局组件：`front/src/components`
- UI 原子组件：`front/src/components/ui`

不要绕过现有 UI 组件重复造轮子。优先复用：

- `Button`
- `Input`
- `Select`
- `Dialog`
- `Table`
- `Checkbox`
- `Card`
- `Badge`
- `Pagination`
- `Popover`
- `Toast`

强制规则：凡是 shadcn-vue / 当前 `components/ui` 已提供，或可通过 shadcn-vue 正常引入的控件，都必须使用对应组件，不得用原生 HTML 控件或页面内自制实现替代。包括但不限于按钮、输入框、选择器、开关、复选框、表格、分页、菜单、头像、提示、弹窗、抽屉、标签页和折叠区域。新增自定义组件前先检查现有组件目录与 shadcn registry。

筛选与选择规则：

- 枚举、状态、关联实体等有限选项优先使用 `Select` / `Combobox`，不得要求用户手输 key 或内部 ID。
- 选项必须显示可辨识的名称或业务 label；key 只能作为必要的次级技术信息。
- 筛选区默认只展示最高频条件，其余条件放入 `Popover` / 可折叠的更多筛选区域。
- 下拉、枚举、开关和关联实体等离散筛选默认选择后立即生效；文本、时间和数值输入保留草稿，由“应用”按钮统一提交。两类状态必须分离，离散筛选生效时不得顺带提交尚未完成的输入草稿。
- 渠道与模型等存在父子关系的选项优先使用可键盘、触屏操作的层级选择器；展示名称，父项可直接筛选，子项用于精确筛选。

补充规则：

- 面向用户展示的业务枚举、Meter、协议、状态等代码值必须通过集中维护的 label/i18n 映射显示名称；不得因为翻译路径缺失而回退展示原始 key。筛选、表格、预览、错误明细和 hover 内容遵循同一规则。
- 可选数字输入必须区分空值与数值零。新建时默认留空；构造请求时省略空值，显式输入的 `0` 必须保留；预览和详情展示已存在的零值，不为不存在的空值生成占位数据。
- 对附加说明、warning 详情、fallback 信息、帮助提示等次级信息，优先使用 `Popover`，不要默认直接展开。
- 不要优先依赖浏览器原生 `title` 承载主要交互信息，除非只是极轻量的临时提示。
- 可选指标没有事实值时不渲染对应项目；仅当零值本身具有业务含义时展示零。不得用 `-`、`—` 或空卡片代替不存在的可选数据。
- 金额必须携带币种。不同币种的金额不得直接相加；汇总视图应按币种分组展示，或使用有明确汇率证据的统一结算币种。
- 依赖 hover 展示的内容必须同时提供键盘 focus 和触屏 click 的访问路径。

## 3. 视觉系统

### 3.1 色彩

默认只使用灰阶，强调色只用于交互态和选中态。

```txt
页面背景: bg-gray-50
卡片/表格/弹窗: bg-white
主要文字: text-gray-900
正文文字: text-gray-600
辅助文字: text-gray-500 / text-gray-400
边框: border-gray-200
弱分隔线: border-gray-100
表头背景: bg-gray-50/80
```

规则：

- 不要做大面积彩色背景。
- 不要引入渐变、发光、玻璃拟态、重阴影。
- 删除/危险态仅在按钮 hover、提示和错误态中使用红色。

### 3.2 阴影与边框

- 卡片、表格、表单区、弹窗优先用边框，不用阴影。
- 常用外框：`border border-gray-200 rounded-lg`
- 弱分隔：`border-t border-gray-100`
- 避免把信息页拆成大量小卡片，这会削弱阅读连续性和聚焦。连续信息优先使用分组列表、`dl`、带分隔线的网格或表格行；只有需要强调单个核心指标时才使用卡片。
- 避免反复使用 `border border-gray-200` 包裹每个信息块，这会快速把页面做成一堆伪卡片。信息页优先依靠留白、对齐、`border-b` / `divide-*` 分隔，而不是给每个区块单独画边框。
- 圆角外框只用于真正独立的页面区域、表格、弹层或需要明确边界的表单容器。不要给每个字段、统计、说明、列表行或普通块级元素套圆角矩形。

### 3.3 排版

- 页面标题：`text-lg font-semibold text-gray-900 tracking-tight sm:text-xl`
- 页面描述：`mt-1 text-sm text-gray-500`
- 区块标题：`text-base font-semibold text-gray-900`
- 表头：`text-xs font-medium text-gray-500 uppercase tracking-wider`
- 正文：`text-sm`
- 技术值：`font-mono text-xs text-gray-600`
- 必填星号：`<span class="text-red-500 ml-0.5">*</span>`

## 4. 移动端与响应式规范

这是当前技能必须覆盖的重点。已落地的全局基线在 `front/src/style.css`，新增页面或重构页面时应优先复用，不要自行发明另一套骨架。

### 4.1 全局基线

已存在的通用类：

- `.app-page`
- `.app-page-shell`
- `.app-page-shell--narrow`
- `.app-section`
- `.app-stack-sm`
- `.app-stack-md`
- `.app-scroll-x`

含义：

- `app-page`：页面外层，负责统一 padding 和 safe area。
- `app-page-shell`：页面内容壳层，负责统一最大宽度和纵向节奏。
- `app-page-shell--narrow`：编辑页等窄内容页面。
- `app-scroll-x`：需要横向滚动的局部容器。

规则：

- 页面不要再直接从 `p-6` 起手，优先使用 `app-page` 和 `app-page-shell`。
- 不要假定 `100vh` 稳定，优先使用现有 `min-h-dvh` / `100dvh` 基线。
- 不要让 `body` 或页面主容器出现无意义横向滚动。

### 4.2 页面头部

默认布局中的页面头部由全局 layout 统一提供，页面通过路由元信息或共享状态提供标题和操作。页面内部不再重复渲染标题、描述和同一组操作。

统一模式：

```vue
<header class="...">
  <h1><!-- 当前页面标题，无描述 --></h1>
  <div class="...">
    <!-- 页面操作，不提供刷新按钮 -->
    <!-- 用户头像及下拉菜单 -->
  </div>
</header>
```

规则：

- 标题区只展示页面标题，不展示页面描述。
- 右侧依次放当前页面主要操作和用户头像；页面原有顶部操作迁移到此区域。
- 全局头部和页面操作区不提供刷新按钮。
- 用户头像菜单提供设置、语言切换和退出登录。
- 设置页不使用默认主框架，使用独立的设置布局。

### 4.3 导航

当前布局基线：

- 桌面端：固定侧栏 + 独立滚动的右侧内容区，侧栏自身不随页面滚动；侧栏可折叠。
- 移动端：顶部栏 + 抽屉导航 + 遮罩。

规则：

- 修改主布局时必须同时考虑桌面和移动端两套表现。
- 侧栏顶部固定展示产品图标、产品名称和收起按钮；收起后同一区域保留展开按钮。
- 语言切换与退出登录只放在用户头像菜单，不放在侧栏或移动端顶部的独立入口。
- 移动端顶部栏要保证页面标题、菜单按钮、页面主要操作和用户头像可达。
- 抽屉打开时要考虑遮罩、路由切换自动关闭、`body` 滚动锁定。

### 4.4 表单响应式

- 单列优先，桌面再增强双列。
- 已有 `grid grid-cols-2 gap-4` 的表单，响应式改造时优先改成 `grid grid-cols-1 sm:grid-cols-2 gap-4`。
- Select 触发器在表单中显式加 `class="w-full"`。
- Checkbox / 开关项放入带边框容器：
  `flex items-center justify-between p-3.5 border border-gray-200 rounded-lg`

### 4.5 表格与列表

- 桌面端可以保留表格。
- 移动端如果列很多，不要只依赖横向滚动，应优先考虑卡片化。
- 仍需保留表格时，用带边框容器包裹，并确保滚动只发生在局部。
- 表格操作使用带文字的 `Button`；只直接展示一到两个最高频操作，其余操作放入 `DropdownMenu`。
- 列表默认隐藏内部 ID、版本号、重复描述及无助于当前操作的字段。
- 服务端列表接口支持分页时，表格必须使用 `Pagination` 并保留筛选条件；不支持时应评估补充服务端分页，而不是无限渲染。

基础样式：

- 外层：`border border-gray-200 rounded-lg overflow-hidden`
- 表头行：`bg-gray-50/80 hover:bg-gray-50/80`
- 操作列：`text-right`

### 4.6 弹窗与抽屉 (Dialog & Drawer/Sheet)

后台界面需高度重视上下文保持（Context-preserving），不要让复杂子实体的操作轻易跳转新页面或堆叠在无尽的超长页面中。这能有效解决“弹窗不足”导致的交互割裂感。

- **Dialog (居中对话框)**:
  - 适用：简单的危险确认（删除）、极少字段的快速输入（如选择框）、信息提示。
  - 尺寸：简单 `max-w-lg`，复杂上限 `max-w-3xl`。
- **Drawer / Sheet (侧边/底部抽屉)**:
  - 适用：子实体的新建与编辑（如在 Provider 中独立编辑 Model）、包含说明的复杂表单、向导流程。
  - 桌面端：优先通过 `vaul-vue` 的 `Drawer` 组件配合 `direction="right"` 实现从右侧划出的面板（即 Sheet），以便在不离开父级列表/页面的前提下完成深层操作。
  - 移动端：保持 `direction="bottom"` 作为底部抽屉，避免屏幕局促。
- 无论 Dialog 还是 Drawer，在移动端必须考虑：
  - 宽度占满或留出安全边距
  - 内容区必须可独立滚动，不穿透到底层
  - 底部操作按钮必须固定悬浮，稳定可见

### 4.7 复杂长页面的布局 (Tabs)

- 对于包含多维度配置的页面（如 `ProviderEditPage`），应避免单一的垂直长滚动。
- 如果区块超过 3 个或高度超过 2 屏，应优先引入 `Tabs` 组件将内容分类（例如分为：基本信息 / 包含模型 / 凭证关联 / 高级设置）。
- 对于极其复杂的关联聚合页，也可以考虑“左侧次级导航 + 右侧滚动区”的经典控制台模式。

### 4.8 安全区

项目已经引入 safe area 变量与 `viewport-fit=cover`。在移动端顶部栏、底部按钮区、全屏弹层中，优先复用现有基线，不要硬编码设备特例。

## 5. 组件使用规范

### 5.1 Button

- 页面主操作：`variant="outline"`，通常配 Lucide 图标
- 保存：`variant="default"`
- 取消：`variant="ghost" class="text-gray-600"`
- 表格编辑：`variant="ghost" size="sm"`
- 表格删除：`variant="ghost" size="sm" class="text-gray-400 hover:text-red-600"`

图标尺寸：

- 常规按钮：`h-4 w-4 mr-1.5`
- 表格操作：`h-3.5 w-3.5 mr-1`

### 5.2 Badge

- 状态/枚举：`variant="secondary"` + `font-mono text-xs`
- 次级标签：`variant="outline"` + `text-xs`

### 5.3 Checkbox

- 禁止原生 `<input type="checkbox">`
- 统一使用 `@/components/ui/checkbox`

### 5.4 空状态

- 外层：`flex flex-col items-center justify-center py-20`
- 图标：`h-10 w-10 stroke-1 text-gray-400`
- 文案：`text-sm font-medium text-gray-500`

### 5.5 加载状态

- 外层：`flex items-center justify-center py-16`
- 图标：`<Loader2 class="h-5 w-5 animate-spin" />`

## 6. 推荐页面模板

### 6.1 CRUD 页面

优先使用 `CrudPageLayout.vue`，不要重复实现页面外层、标题区和状态区。

### 6.2 自定义页面

当页面不适合 `CrudPageLayout` 时，至少复用：

- `app-page`
- `app-page-shell`
- 移动端优先的标题区布局

## 7. 当前仓库中的已知方向

在本仓库里设计或改页面时，优先遵守这几个方向：

- 已完成：
  - 全局移动端 spacing / safe area / `dvh` 基线
  - 默认布局的移动端顶部栏与抽屉导航
  - 页面级统一骨架与标题区模式
- 后续仍会继续加强：
  - UI 原子组件的移动端触控尺寸
  - 弹窗滚动与底部操作区
  - 多列表格页的移动端卡片化
  - 复杂编辑页的单列化与区块重排

这意味着：

- 新增页面应直接站在“移动端已是一级约束”的基础上设计。
- 不要再新增只适合桌面端的大宽度、固定高度、横向挤压布局。

## 8. 禁止事项

1. 不要使用阴影作为主要层次手段。
2. 不要硬编码中文文案，必须走 i18n。
3. 不要引入新的高饱和品牌色体系。
4. 不要绕过现有 UI primitive 直接写原生替代品。
5. 不要默认写死 `p-6`、`max-w-4xl mx-auto` 作为页面骨架，除非与 `app-page-shell--narrow` 等基线兼容。
6. 不要把移动端适配理解为“桌面完成后补几个 `sm:` / `md:`”。
7. 不要在复杂多列表格上只加 `overflow-x-auto` 就算完成移动端支持；先评估是否应改成卡片列表。
8. 不要在页面和表格中堆砌接口返回的全部事实字段、内部 ID、空值或重复信息。
9. 不要用原生 `button`、`select`、checkbox、radio、dialog 等替代已有或可用的 shadcn-vue 组件。
10. 不要在默认页面内容中重复全局 header 已提供的标题和操作，也不要在全局操作区提供刷新按钮。
