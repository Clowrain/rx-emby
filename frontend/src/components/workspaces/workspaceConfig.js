import {
  LayoutDashboard,
  Film,
  Sparkles,
  Image as ImageIcon,
  CloudDownload,
  Compass,
  ListTodo,
  FolderSearch,
  Users,
  Activity,
  Settings2,
  Server,
  Cpu,
  HardDrive
} from 'lucide-vue-next'

export const WORKSPACES = [
  {
    key: 'overview',
    label: '数据总览',
    shortLabel: '总览',
    subtitle: '查看片库规模、实时播放与常用片源入口',
    icon: LayoutDashboard,
    defaultSubTab: null,
    keywords: ['首页', '总览', '仪表盘', 'overview', 'dashboard', '统计'],
    subTabs: []
  },
  {
    key: 'library',
    label: '片库与栏目',
    shortLabel: '片库',
    subtitle: '浏览已入库作品、编排客户端栏目与设置分类封面',
    icon: Film,
    defaultSubTab: 'poster',
    keywords: ['媒体库', '片库', '作品', 'library'],
    subTabs: [
      {
        key: 'poster',
        label: '海报墙',
        subtitle: '浏览已入库作品、查看片源版本、修正片名匹配或屏蔽条目',
        icon: Film,
        keywords: ['海报', '海报墙', '电影', '剧集', '动漫', '作品', 'poster', 'media']
      },
      {
        key: 'vlib',
        label: '自定义栏目',
        subtitle: '按评分、地区、平台或类型组合规则，在客户端首页生成专属栏目',
        icon: Sparkles,
        keywords: ['栏目', '自定义栏目', '虚拟库', '智能视图', 'vlib', 'smart']
      },
      {
        key: 'covers',
        label: '库封面',
        subtitle: '设置电影、电视剧、动漫、纪录片与综艺的客户端首页封面',
        icon: ImageIcon,
        keywords: ['封面', '库封面', '首页封面', 'covers']
      }
    ]
  },
  {
    key: 'sources',
    label: '片源接入',
    shortLabel: '接入',
    subtitle: '导入 115 与磁力资源、管理订阅发现并同步小雅索引',
    icon: CloudDownload,
    defaultSubTab: 'p115',
    keywords: ['片源', '导入', '资源', '接入', 'sources'],
    subTabs: [
      {
        key: 'p115',
        label: '115 导入',
        subtitle: '提交 115 分享、磁力或 ED2K 链接，管理直挂分享与观察期任务',
        icon: CloudDownload,
        keywords: ['115', '分享', '磁力', 'magnet', 'ed2k', '导入', '网盘', 'p115']
      },
      {
        key: 'discovery',
        label: '发现与订阅',
        subtitle: '搜索 PanSou 与网盘资源，管理追剧订阅与 Telegram 频道自动入库',
        icon: Compass,
        keywords: ['发现', '订阅', '搜索', 'pansou', 'telegram', 'tg', '频道', '追剧', 'discovery', 'ingest']
      },
      {
        key: 'xiaoya',
        label: '小雅同步',
        subtitle: '同步小雅索引（strm.txt）、重解析片名并查看待匹配进度',
        icon: ListTodo,
        keywords: ['小雅', '同步', 'strm', '任务', 'xiaoya', 'tasks', 'alist']
      }
    ]
  },
  {
    key: 'directory',
    label: '目录与识别',
    shortLabel: '识别',
    subtitle: '管理来源目录、处理未归类文件夹并测试片名识别规则',
    icon: FolderSearch,
    defaultSubTab: null,
    keywords: ['目录', '识别', '未归类', '过滤', '规则', '测试', '匹配', 'sync', 'directory', 'recognizer'],
    subTabs: []
  },
  {
    key: 'users',
    label: '用户与会话',
    shortLabel: '用户',
    subtitle: '管理家庭成员账号、分类访问权限与当前正在播放的设备',
    icon: Users,
    defaultSubTab: 'accounts',
    keywords: ['用户', '成员', '设备', '会话', '播放', 'users'],
    subTabs: [
      {
        key: 'accounts',
        label: '用户与权限',
        subtitle: '管理家庭成员账号、媒体分类权限与已登录客户端设备',
        icon: Users,
        keywords: ['用户', '账号', '权限', '设备', '客户端', 'emby', 'infuse', 'accounts']
      },
      {
        key: 'sessions',
        label: '实时会话',
        subtitle: '查看正在播放的设备、播放进度与下一集直链预热状态',
        icon: Activity,
        keywords: ['实时会话', '正在播放', '播放', '直链', 'sessions', 'playback']
      }
    ]
  },
  {
    key: 'system',
    label: '系统与维护',
    shortLabel: '系统',
    subtitle: '调整网关与匹配配置、查看运行资源占用并管理图片缓存',
    icon: Settings2,
    defaultSubTab: 'config',
    keywords: ['系统', '维护', '设置', '运维', 'system'],
    subTabs: [
      {
        key: 'config',
        label: '系统设置',
        subtitle: '配置小雅 / AList 网关、TMDB 密钥与代理，以及数据备份与迁移',
        icon: Server,
        keywords: ['设置', '配置', '网关', 'tmdb', '代理', '备份', '迁移', 'config', 'settings']
      },
      {
        key: 'resources',
        label: '资源与存储',
        subtitle: '查看进程 CPU、内存、内嵌 SQLite 与磁盘占用及每日峰值记录',
        icon: Cpu,
        keywords: ['资源', '监控', '存储', 'cpu', '内存', '磁盘', 'sqlite', 'resources']
      },
      {
        key: 'cache',
        label: '图片缓存',
        subtitle: '查看本地海报缓存占用、清理过期图片并设置空间上限',
        icon: HardDrive,
        keywords: ['图片缓存', '海报缓存', '缓存', '清理', 'cache']
      }
    ]
  }
]

export const WORKSPACE_MAP = Object.fromEntries(WORKSPACES.map((w) => [w.key, w]))

export const DEFAULT_SUB_TABS = {
  library: 'poster',
  sources: 'p115',
  users: 'accounts',
  system: 'config'
}

// 兼容旧版 13 菜单 key 与别名
export const LEGACY_ROUTE_MAP = {
  overview: { workspace: 'overview', subTab: null },
  poster: { workspace: 'library', subTab: 'poster' },
  vlib: { workspace: 'library', subTab: 'vlib' },
  covers: { workspace: 'library', subTab: 'covers' },
  p115: { workspace: 'sources', subTab: 'p115' },
  discovery: { workspace: 'sources', subTab: 'discovery' },
  tasks: { workspace: 'sources', subTab: 'xiaoya' },
  xiaoya: { workspace: 'sources', subTab: 'xiaoya' },
  sync: { workspace: 'directory', subTab: null },
  directory: { workspace: 'directory', subTab: null },
  users: { workspace: 'users', subTab: 'accounts' },
  accounts: { workspace: 'users', subTab: 'accounts' },
  sessions: { workspace: 'users', subTab: 'sessions' },
  config: { workspace: 'system', subTab: 'config' },
  resources: { workspace: 'system', subTab: 'resources' },
  cache: { workspace: 'system', subTab: 'cache' }
}

export function resolveNavigationTarget(input, rememberedSubTabs = DEFAULT_SUB_TABS) {
  if (!input) return { workspace: 'overview', subTab: null }

  if (typeof input === 'string') {
    if (WORKSPACE_MAP[input]) {
      const ws = WORKSPACE_MAP[input]
      return {
        workspace: ws.key,
        subTab: ws.defaultSubTab ? rememberedSubTabs[ws.key] || ws.defaultSubTab : null
      }
    }
    if (LEGACY_ROUTE_MAP[input]) {
      return { ...LEGACY_ROUTE_MAP[input] }
    }
    return { workspace: 'overview', subTab: null }
  }

  const rawWorkspace = input.workspace || input.tab
  if (rawWorkspace && WORKSPACE_MAP[rawWorkspace]) {
    const ws = WORKSPACE_MAP[rawWorkspace]
    const requestedSub = input.subTab
    const validSub =
      requestedSub && ws.subTabs.some((t) => t.key === requestedSub)
        ? requestedSub
        : ws.defaultSubTab
          ? rememberedSubTabs[ws.key] || ws.defaultSubTab
          : null
    return { workspace: ws.key, subTab: validSub }
  }

  if (rawWorkspace && LEGACY_ROUTE_MAP[rawWorkspace]) {
    const mapped = LEGACY_ROUTE_MAP[rawWorkspace]
    return {
      workspace: mapped.workspace,
      subTab: input.subTab || mapped.subTab
    }
  }

  return { workspace: 'overview', subTab: null }
}

export function parseHashRoute(hash, rememberedSubTabs = DEFAULT_SUB_TABS) {
  const cleaned = String(hash || '')
    .replace(/^#\/?/, '')
    .trim()
  if (!cleaned) return null
  const [first, second] = cleaned.split('/').filter(Boolean)
  if (!first) return null
  if (WORKSPACE_MAP[first]) {
    const ws = WORKSPACE_MAP[first]
    const validSub =
      second && ws.subTabs.some((t) => t.key === second)
        ? second
        : ws.defaultSubTab
          ? rememberedSubTabs[ws.key] || ws.defaultSubTab
          : null
    return { workspace: ws.key, subTab: validSub }
  }
  if (LEGACY_ROUTE_MAP[first]) {
    return { ...LEGACY_ROUTE_MAP[first] }
  }
  return null
}

export function formatHashRoute(workspace, subTab) {
  if (!workspace || workspace === 'overview') return '#/overview'
  const ws = WORKSPACE_MAP[workspace]
  if (!ws) return '#/overview'
  if (ws.subTabs.length && subTab) {
    return `#/${ws.key}/${subTab}`
  }
  return `#/${ws.key}`
}

export function getActiveMeta(workspaceKey, subTabKey) {
  const ws = WORKSPACE_MAP[workspaceKey] || WORKSPACE_MAP.overview
  const sub = subTabKey ? ws.subTabs.find((t) => t.key === subTabKey) : null
  return {
    workspaceTitle: ws.label,
    subTabLabel: sub?.label || '',
    title: ws.label,
    subtitle: sub?.subtitle || ws.subtitle,
    documentTitle: sub ? `${sub.label} · ${ws.label}` : ws.label
  }
}

export const COMMAND_PALETTE_ENTRIES = WORKSPACES.flatMap((ws) => {
  if (!ws.subTabs.length) {
    return [
      {
        id: ws.key,
        workspace: ws.key,
        subTab: null,
        label: ws.label,
        groupTitle: '工作台',
        description: ws.subtitle,
        icon: ws.icon,
        keywords: [ws.key, ws.label, ...ws.keywords]
      }
    ]
  }
  return ws.subTabs.map((sub) => ({
    id: `${ws.key}:${sub.key}`,
    workspace: ws.key,
    subTab: sub.key,
    label: sub.label,
    groupTitle: ws.label,
    description: sub.subtitle,
    icon: sub.icon,
    keywords: [ws.key, ws.label, sub.key, sub.label, ...ws.keywords, ...sub.keywords]
  }))
})
