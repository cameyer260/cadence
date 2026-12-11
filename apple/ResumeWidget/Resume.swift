import SwiftUI
import WidgetKit

struct Entry: TimelineEntry {
    var date = Date()
    let title, chapter: String
    let progress: Double
}
struct Provider: TimelineProvider {
    func current() -> Entry {
        let store=UserDefaults(suiteName:"group.dev.christophermeyer.cadence")
        return Entry(title:store?.string(forKey:"title") ?? "Cadence",
                     chapter:store?.string(forKey:"chapter") ?? "Library",
                     progress:store?.double(forKey:"fraction") ?? 0)
    }
    func placeholder(in context:Context)->Entry { current() }
    func getSnapshot(in context:Context,completion:@escaping(Entry)->Void) { completion(current()) }
    func getTimeline(in context:Context,completion:@escaping(Timeline<Entry>)->Void) {
        completion(Timeline(entries:[current()],policy:.never))
    }
}
struct ResumeView: View {
    @Environment(\.widgetFamily) var family
    let entry:Entry
    var body: some View {
        Group {
            if family == .accessoryCircular {
                Gauge(value:min(1,max(0,entry.progress))) { Image(systemName:"headphones") }
                    .gaugeStyle(.accessoryCircularCapacity)
            } else {
                VStack(alignment:.leading) {
                    Label("Cadence",systemImage:"headphones").foregroundStyle(.orange).font(.caption2)
                    Text(entry.title).bold().lineLimit(1)
                    Text(entry.chapter+" · Resume").font(.caption2).lineLimit(1)
                    ProgressView(value:min(1,max(0,entry.progress))).tint(.orange)
                }
            }
        }.widgetURL(URL(string:"cadence://resume")).containerBackground(for:.widget) { Color.black }
    }
}
@main struct ResumeWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind:"CadenceResume",provider:Provider()) { ResumeView(entry:$0) }
            .configurationDisplayName("Resume Cadence")
            .description("Continue your last downloaded book.")
            .supportedFamilies([.accessoryRectangular,.accessoryCircular])
    }
}
