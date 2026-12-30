//! Bilingual UI strings for app chrome (forms owns its own inline copy).

#[derive(Clone, Copy)]
pub struct Strings {
    chinese: bool,
}

impl Strings {
    pub fn new(chinese: bool) -> Self {
        Self { chinese }
    }

    pub fn is_chinese(self) -> bool {
        self.chinese
    }

    fn s(self, en: &'static str, zh: &'static str) -> &'static str {
        if self.chinese { zh } else { en }
    }

    pub fn title(self) -> &'static str {
        "Nexthrum"
    }
    pub fn messages(self) -> &'static str {
        self.s("Messages", "消息")
    }
    pub fn reconnect(self) -> &'static str {
        self.s("Reconnect", "重新连接")
    }
    pub fn settings(self) -> &'static str {
        self.s("Settings", "设置")
    }
    pub fn search_placeholder(self) -> &'static str {
        self.s("Search messages", "搜索消息")
    }
    pub fn cached(self, n: usize) -> String {
        if self.chinese {
            format!("已缓存 {n} 条")
        } else {
            format!("{n} cached")
        }
    }
    pub fn unread(self, n: i64) -> String {
        if self.chinese {
            format!("{n} 条未读")
        } else if n == 1 {
            "1 unread".into()
        } else {
            format!("{n} unread")
        }
    }
    pub fn connected(self) -> &'static str {
        self.s("Connected", "已连接")
    }
    pub fn connecting(self) -> &'static str {
        self.s("Connecting…", "正在连接…")
    }
    pub fn disconnected(self) -> &'static str {
        self.s("Disconnected", "未连接")
    }
    pub fn all_sources(self) -> &'static str {
        self.s("All Apps", "全部应用")
    }
    pub fn clear_all(self) -> &'static str {
        self.s("Clear All…", "全部清空…")
    }
    pub fn empty_title(self) -> &'static str {
        self.s("No messages yet", "暂无消息")
    }
    pub fn empty_hint(self) -> &'static str {
        self.s(
            "Configure your Gotify server in Settings to start receiving messages",
            "在设置中配置 Gotify 服务器以开始接收消息",
        )
    }
    pub fn open_settings(self) -> &'static str {
        self.s("Open settings", "打开设置")
    }
    pub fn no_matches(self, query: &str) -> String {
        if self.chinese {
            format!("没有与 “{query}” 匹配的消息")
        } else {
            format!("No message matches “{query}”")
        }
    }
    pub fn no_title(self) -> &'static str {
        self.s("No Title", "无标题")
    }
    pub fn copy(self) -> &'static str {
        self.s("Copy", "复制")
    }
    pub fn copied(self) -> &'static str {
        self.s("Copied to clipboard", "已复制到剪贴板")
    }
    pub fn mark_read(self) -> &'static str {
        self.s("Mark as Read", "标记为已读")
    }
    pub fn delete(self) -> &'static str {
        self.s("Delete", "删除")
    }
    pub fn back(self) -> &'static str {
        self.s("Back", "返回")
    }
    pub fn detail(self) -> &'static str {
        self.s("Message", "消息详情")
    }
    pub fn from(self, label: &str) -> String {
        if self.chinese {
            format!("来源 · {label}")
        } else {
            format!("From · {label}")
        }
    }
    pub fn priority(self, p: i64) -> String {
        if self.chinese {
            format!("优先级 P{p}")
        } else {
            format!("Priority P{p}")
        }
    }
    pub fn received(self, at: &str) -> String {
        if self.chinese {
            format!("时间 · {at}")
        } else {
            format!("Received · {at}")
        }
    }
    pub fn copy_content(self) -> &'static str {
        self.s("Copy content", "复制内容")
    }
    pub fn clear_title(self) -> &'static str {
        self.s("Clear All Messages", "清空全部消息")
    }
    pub fn clear_body(self) -> &'static str {
        self.s(
            "Clear all cached messages on this device? This cannot be undone.",
            "确定要清空本机全部缓存消息吗？此操作无法撤销。",
        )
    }
    pub fn clear_sync(self) -> &'static str {
        self.s(
            "Also delete all messages from the server",
            "同时删除服务器上的全部消息",
        )
    }
    pub fn cancel(self) -> &'static str {
        self.s("Cancel", "取消")
    }
    pub fn confirm_clear(self) -> &'static str {
        self.s("Clear All", "全部清空")
    }
    pub fn delete_title(self) -> &'static str {
        self.s("Delete Message", "删除消息")
    }
    pub fn delete_body(self) -> &'static str {
        self.s(
            "Delete this cached message from this device?",
            "确定要从本机删除这条缓存消息吗？",
        )
    }
    pub fn confirm_delete(self) -> &'static str {
        self.s("Delete", "删除")
    }
    pub fn update_available(self, version: &str) -> String {
        if self.chinese {
            format!("发现新版本 {version}")
        } else {
            format!("Version {version} is available")
        }
    }
    pub fn update_downloading(self) -> &'static str {
        self.s("Downloading update…", "正在下载更新…")
    }
    pub fn update_ready(self) -> &'static str {
        self.s(
            "Update downloaded — restart to finish",
            "新版本已下载，重启即可完成更新",
        )
    }
    pub fn update_failed(self, reason: &str) -> String {
        if self.chinese {
            format!("更新失败：{reason}")
        } else {
            format!("Update failed: {reason}")
        }
    }
    pub fn update_install(self) -> &'static str {
        self.s("Download update", "下载更新")
    }
    pub fn update_restart(self) -> &'static str {
        self.s("Restart now", "立即重启")
    }
    pub fn update_later(self) -> &'static str {
        self.s("Later", "暂不更新")
    }
    pub fn settings_saved(self) -> &'static str {
        self.s("Settings saved", "设置已保存")
    }
    pub fn settings_saved_but(self, detail: &str) -> String {
        if self.chinese {
            format!("设置已保存，但{detail}")
        } else {
            format!("Settings saved, but {detail}")
        }
    }
    pub fn autostart_failed(self, err: &str) -> String {
        if self.chinese {
            format!("开机启动设置失败：{err}")
        } else {
            format!("launch at login failed: {err}")
        }
    }
    pub fn prefs_failed(self, err: &str) -> String {
        if self.chinese {
            format!("本机偏好保存失败：{err}")
        } else {
            format!("host preferences failed: {err}")
        }
    }
    pub fn test_success(self, message: &str) -> String {
        if self.chinese {
            format!("连接成功：{message}")
        } else {
            format!("Connection OK: {message}")
        }
    }
    pub fn test_failed(self, err: &str) -> String {
        if self.chinese {
            format!("连接测试失败：{err}")
        } else {
            format!("Connection test failed: {err}")
        }
    }
    pub fn minimize(self) -> &'static str {
        self.s("Minimize", "最小化")
    }
    pub fn maximize(self) -> &'static str {
        self.s("Maximize", "最大化")
    }
    pub fn restore(self) -> &'static str {
        self.s("Restore", "还原")
    }
    pub fn close(self) -> &'static str {
        self.s("Close", "关闭")
    }
    pub fn searching(self) -> &'static str {
        self.s("Searching…", "搜索中…")
    }
    pub fn light(self) -> &'static str {
        self.s("Light", "浅色")
    }
    pub fn dark(self) -> &'static str {
        self.s("Dark", "深色")
    }
    pub fn client_unavailable(self) -> &'static str {
        self.s("The client is unavailable", "客户端不可用")
    }
    pub fn settings_not_ready(self) -> &'static str {
        self.s(
            "Settings are still loading — please try again",
            "设置尚未加载完成，请稍后重试",
        )
    }
    pub fn platform_unavailable(self) -> &'static str {
        self.s("System integration is unavailable", "系统平台能力不可用")
    }
    pub fn test_timed_out(self) -> &'static str {
        self.s("Connection test timed out", "连接测试超时")
    }
    pub fn save_in_progress(self) -> &'static str {
        self.s(
            "Another save is already in progress — please wait",
            "已有保存在进行中，请稍候",
        )
    }
}
