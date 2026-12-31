export function mediaSourceLabel(provider, path) {
  switch (provider) {
    case 'xiaoya_strm':
      return '小雅'
    case 'p115_share':
      return '115 分享'
    case 'p115_drive':
      return '115 网盘'
    default:
      // 作品详情目前只返回片源路径，115 分享导入使用 /115/<分享码>/ 前缀。
      return !provider && path?.startsWith('/115/') ? '115 分享' : ''
  }
}
