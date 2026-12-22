import SwiftUI
import WatchKit
import CadenceKit

@MainActor final class Delegate: NSObject, WKApplicationDelegate {
    let store = Library()
    lazy var player = Player(library:store)
    func handle(_ backgroundTasks:Set<WKRefreshBackgroundTask>) {
        for task in backgroundTasks {
            if let download=task as? WKURLSessionRefreshBackgroundTask {
                store.afterBackgroundTransfers { download.setTaskCompletedWithSnapshot(false) }
            } else { task.setTaskCompletedWithSnapshot(false) }
        }
    }
}
@main struct WatchApp: App {
    @WKApplicationDelegateAdaptor(Delegate.self) private var delegate
    var body: some Scene {
        WindowGroup {
            WatchShelf().tint(.orange)
                .environmentObject(delegate.store).environmentObject(delegate.player)
        }
    }
}
struct WatchShelf: View {
    @EnvironmentObject var store:Library
    @EnvironmentObject var player:Player
    @Environment(\.scenePhase) var phase
    @State private var showing=false
    var body: some View {
        NavigationStack {
            List {
                if !store.configured { Text("Save your Access token in Cadence on iPhone first.") }
                if let issue=store.notice {
                    Button(issue) { store.notice=nil;store.flush() }
                }
                if let e=store.offer,let b=store.books.first(where:{$0.id==e.book_id}),store.local(b) {
                    Button("Resume at "+clock(e.audio_offset_ms)) { store.offer=nil;open(b) }
                }
                Section("On Watch") {
                    ForEach(store.books.filter(store.local)) { b in
                        Button { open(b) } label: { Row(book:b,local:true) }.accessibilityIdentifier("watchBook")
                            .swipeActions { Button("Remove",role:.destructive) { player.remove(b) } }
                    }
                }
                Section("Cloud Library") {
                    ForEach(store.books.filter { !store.local($0) }) { b in
                        Button { store.download(b) } label: { Row(book:b,local:false) }.accessibilityIdentifier("cloudBook")
                            .disabled(!b.ready || store.downloading.contains(b.id))
                    }
                }
                let free=(try? FileManager.default.attributesOfFileSystem(forPath:NSHomeDirectory())[.systemFreeSize] as? NSNumber)?.int64Value ?? 0
                Text(ByteCountFormatter.string(fromByteCount:free,countStyle:.file)+" free").font(.caption2)
                Button("Sync now") { store.flush() }
            }.navigationTitle("Cadence")
                .navigationDestination(isPresented:$showing) { WatchPlayer() }
        }.onOpenURL { url in
            if url.scheme=="cadence",let b=store.books.first(where:{$0.id==store.lastBookID}),store.local(b) {
                open(b)
                if !player.playing { player.play() }
            }
        }.onChange(of:phase) { _,_ in store.flush() }
    }
    func open(_ b:Book) {
        if player.book?.id != b.id || !player.playing { player.open(b) }
        showing=true
    }
}
struct Row: View {
    @EnvironmentObject var store: Library
    let book:Book
    let local:Bool
    var body: some View {
        HStack {
            if let image=UIImage(contentsOfFile:store.coverURL(book).path) {
                Image(uiImage:image).resizable().scaledToFit().frame(width:30)
            } else { Image(systemName:"book.closed.fill").foregroundStyle(.orange) }
            VStack(alignment:.leading) {
                Text(book.title).font(.caption.bold()).lineLimit(2)
                Text(book.author).lineLimit(1).foregroundStyle(.secondary)
                Text(local ? store.storage(book):book.stage).foregroundStyle(.secondary)
            }.font(.caption2)
            Spacer()
            if local {
                let fraction=Double(store.position(book)?.audio_offset_ms ?? 0)/Double(max(1,book.duration_ms))
                ZStack {
                    Circle().stroke(.gray.opacity(0.3),lineWidth:2)
                    Circle().trim(from:0,to:fraction).stroke(.orange,lineWidth:2).rotationEffect(.degrees(-90))
                    Text(fraction,format:.percent.precision(.fractionLength(0))).font(.system(size:10))
                }.frame(width:34,height:34)
            } else if store.downloading.contains(book.id) { ProgressView() }
            else if book.ready { Image(systemName:"icloud.and.arrow.down") }
        }
    }
}
struct WatchPlayer: View {
    @EnvironmentObject var store:Library
    @EnvironmentObject var player:Player
    var body: some View {
        TabView {
            VStack(spacing:4) {
                if let book=player.book {
                    if let image=UIImage(contentsOfFile:store.coverURL(book).path) {
                        Image(uiImage:image).resizable().scaledToFit().frame(maxHeight:46)
                    }
                    Text(book.title).font(.caption.bold()).lineLimit(1)
                    Text((player.chapter?.title ?? "")+" · "+clock(player.ms)).font(.caption2).lineLimit(1)
                        .accessibilityIdentifier("watchTime")
                    HStack(spacing:6) {
                        Button("Back 15 seconds",systemImage:"gobackward.15") { player.skip(-15) }
                            .accessibilityIdentifier("skipBack")
                        Button("Play or pause",systemImage:player.playing ? "pause.circle.fill":"play.circle.fill") { player.toggle() }
                            .font(.system(size:48)).foregroundStyle(.orange)
                            .accessibilityIdentifier("play").accessibilityValue(player.playing ? "Playing":"Paused")
                        Button("Forward 15 seconds",systemImage:"goforward.15") { player.skip(15) }
                            .accessibilityIdentifier("skipForward")
                    }.buttonStyle(.plain).labelStyle(.iconOnly).font(.title2)
                    PlaybackMenus(player).controlSize(.mini)
                }
            }
            NowPlayingView()
            List(player.manifest?.chapters ?? []) { c in
                Button(c.title) { player.go(c.sentence_start) }.foregroundStyle(player.chapter?.index==c.index ? Color.orange:Color.white)
            }
        }.tabViewStyle(.page(indexDisplayMode:.never))
    }
}
