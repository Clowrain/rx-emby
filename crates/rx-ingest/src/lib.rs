pub mod enqueue;
pub mod search;
pub mod subscription;
pub mod telegram;

pub use enqueue::{enqueue_search_results, enqueue_text};
pub use search::{
    HttpPluginSearcher, PansouSearcher, ResourceSearcher, SearchAggregator, SearchResultItem,
};
pub use subscription::SubscriptionRunner;
pub use telegram::TelegramBotRunner;

fn matches_keywords(text: &str, include: &[String], exclude: &[String]) -> bool {
    let text = text.to_lowercase();
    let contains = |keywords: &[String]| {
        keywords
            .iter()
            .any(|keyword| text.contains(&keyword.to_lowercase()))
    };
    (include.is_empty() || contains(include)) && !contains(exclude)
}
