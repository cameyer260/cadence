import SwiftUI
import CadenceKit

@MainActor final class AppDelegate: NSObject, UIApplicationDelegate {
    let library = Library()
    lazy var player = Player(library:library)
    func application(_ application:UIApplication,handleEventsForBackgroundURLSession identifier:String,
                     completionHandler:@escaping () -> Void) {
        library.afterBackgroundTransfers(completionHandler)
    }
}

@main struct CadenceApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    var body: some Scene {
        WindowGroup {
            Shelf().environmentObject(delegate.library).environmentObject(delegate.player)
                .tint(.orange).preferredColorScheme(.dark)
        }
    }
}

struct Cover: View {
    @EnvironmentObject var store: Library
    let book: Book
    var body: some View {
        ZStack {
            if let image = UIImage(contentsOfFile:store.coverURL(book).path) {
                Image(uiImage:image).resizable().scaledToFit()
            } else {
                LinearGradient(colors:[Color(red:0.25,green:0.32,blue:0.36),.black],startPoint:.top,endPoint:.bottom)
                VStack { Text(book.title).font(.system(.headline,design:.serif)); Image(systemName:"book") }
                    .multilineTextAlignment(.center).padding(6)
            }
        }.aspectRatio(0.74,contentMode:.fit).clipShape(RoundedRectangle(cornerRadius:7))
    }
}

struct Shelf: View {
    @EnvironmentObject private var store: Library
    @EnvironmentObject private var player: Player
    @Environment(\.scenePhase) var phase
    @State private var query = ""
    @State private var searching = false
    @State private var filter = "All"
    @State private var settings = false
    @State private var session = false
    @State private var selection: Book?
    private var matches: [Book] {
        store.books.filter { b in
            let p = store.position(b)?.audio_offset_ms ?? 0
            return (query.isEmpty || (b.title+b.author).localizedCaseInsensitiveContains(query)) &&
                (filter=="All" || (filter=="Downloaded" && store.local(b)) ||
                 (filter=="In Progress" && p>0 && p<b.duration_ms) || (filter=="Cloud" && !store.local(b)))
        }
    }
    var body: some View {
        NavigationStack {
            ScrollView {
                if searching {
                    TextField("Search title or author",text:$query).textFieldStyle(.roundedBorder).padding(.horizontal)
                }
                HStack {
                    ForEach(["All","Downloaded","In Progress","Cloud"],id:\.self) { f in
                        Button(f) { filter=f }.buttonStyle(.borderedProminent)
                            .tint(filter==f ? Color.orange:Color.white.opacity(0.09))
                            .foregroundStyle(filter==f ? Color.black:Color.white).buttonBorderShape(.capsule)
                    }
                    Spacer(minLength:0)
                }.font(.caption).controlSize(.small).padding(.horizontal)
                if matches.isEmpty {
                    ContentUnavailableView(store.configured ? "No books here":"Connect Cadence",
                        systemImage:"books.vertical",description:Text(store.configured ? "Upload a book on the web or check your filters.":"Enter your Access token in Settings."))
                }
                LazyVGrid(columns:[GridItem(.flexible()),GridItem(.flexible())],spacing:14) {
                    ForEach(matches) { b in
                        Button { selection=b } label: {
                            VStack(alignment:.leading,spacing:4) {
                                let percent = (store.position(b)?.audio_offset_ms ?? 0)*100/max(1,b.duration_ms)
                                Cover(book:b)
                                HStack {
                                    Text(b.format.uppercased())
                                    Spacer()
                                    if store.downloading.contains(b.id) { ProgressView().controlSize(.mini) }
                                    else { Image(systemName:store.local(b) ? "checkmark.circle.fill":"icloud")
                                            .foregroundStyle(store.local(b) ? Color.green:Color.secondary)
                                            .accessibilityLabel(store.local(b) ? "Downloaded":"In cloud") }
                                }.font(.caption2)
                                ProgressView(value:Double(min(100,max(0,percent))),total:100).tint(.orange)
                                Text(b.title).font(.subheadline.bold()).lineLimit(2,reservesSpace:true)
                                Text(b.author).lineLimit(1).foregroundStyle(.secondary)
                                Text(b.ready ? "\(clock(b.duration_ms)) · \(percent)%" : "\(b.stage) · \(b.progress_pct)%")
                                    .foregroundStyle(b.ready ? Color.secondary:Color.orange)
                            }.font(.caption).padding(10).background(Color.white.opacity(0.055),in:.rect(cornerRadius:14))
                        }.buttonStyle(.plain).accessibilityIdentifier("book")
                    }
                }.padding()
            }.background(Color(red:0.075,green:0.07,blue:0.06))
            .refreshable { await store.sync() }
            .navigationTitle("Library")
            .toolbar {
                Button("Search",systemImage:"magnifyingglass") { searching.toggle();query="" }
                Button("Settings",systemImage:"gearshape") { settings=true }
            }
            .safeAreaInset(edge:.bottom) {
                if let b = player.book {
                    HStack {
                        Cover(book:b).frame(width:36,height:48)
                        Button { session=true } label: {
                            VStack(alignment:.leading) {
                                Text(b.title).bold()
                                Text(player.chapter?.title ?? "").foregroundStyle(.secondary)
                            }.lineLimit(1).frame(maxWidth:.infinity,alignment:.leading)
                        }.buttonStyle(.plain).accessibilityIdentifier("nowPlaying")
                        Button("Back 15 seconds",systemImage:"gobackward.15") { player.skip(-15) }
                        Button("Play or pause",systemImage:player.playing ? "pause.circle.fill":"play.circle.fill") {
                            player.toggle()
                        }.font(.largeTitle)
                    }.labelStyle(.iconOnly).font(.subheadline).padding(10).background(.regularMaterial,in:.rect(cornerRadius:18)).padding(.horizontal)
                }
            }
            .safeAreaInset(edge:.top) {
                if let offer=store.offer,let b=store.books.first(where:{$0.id==offer.book_id}) {
                    HStack {
                        Button("Resume from \(offer.device_name) at \(clock(offer.audio_offset_ms))?") {
                            store.offer=nil
                            if store.local(b) { player.open(b);session=true } else { selection=b }
                        }
                        Button("×") { store.offer=nil }
                    }.font(.callout).padding(8)
                }
            }
            .sheet(isPresented:$settings) { Settings() }
            .sheet(item:$selection) { b in
                Details(book:b) { reading,chapter in
                    player.open(b,reading:reading)
                    if let chapter { player.go(chapter.sentence_start) }
                    selection=nil
                    session=true
                }
            }
            .fullScreenCover(isPresented:$session) { Session() }
            .alert("Cadence",isPresented:Binding(get:{store.notice != nil},set:{if !$0 {store.notice=nil}})) {
                Button("OK") { store.notice=nil }
            } message: { Text(store.notice ?? "") }
        }
        .task {
            settings = !store.configured
            await store.sync()
            if player.book == nil, let b=store.books.first(where:{$0.id == store.lastBookID}),store.local(b) {
                player.open(b)
            }
        }
        .onChange(of:phase) { _,value in
            if value == .active { store.flush(); if player.playing { session=true } }
            if value == .background { store.flush() }
        }
    }
}

struct Details: View {
    @EnvironmentObject var store:Library
    @EnvironmentObject var player:Player
    let book: Book
    let open: (Bool,Chapter?)->Void
    var body: some View {
        NavigationStack {
            List {
                VStack(spacing:10) {
                    Cover(book:book).frame(height:190)
                    Text(book.title).font(.title2.bold())
                    Text(book.author).foregroundStyle(.secondary)
                    Text("\(book.format.uppercased()) · \(clock(book.duration_ms))").font(.caption)
                    if store.local(book) {
                        HStack {
                            Button("Listen",systemImage:"headphones") { open(false,nil) }
                                .buttonStyle(.borderedProminent).foregroundStyle(.black)
                            Button("Read",systemImage:"book") { open(true,nil) }.buttonStyle(.bordered)
                        }.controlSize(.large)
                        Button("Remove download · "+store.storage(book)) { player.remove(book) }
                            .buttonStyle(.borderless).font(.footnote)
                    } else if store.downloading.contains(book.id) { ProgressView("Downloading") }
                    else if book.ready {
                        Button("Download book",systemImage:"icloud.and.arrow.down") { store.download(book) }
                            .buttonStyle(.borderedProminent).foregroundStyle(.black)
                    } else { Text(book.error ?? book.stage) }
                }.frame(maxWidth:.infinity).multilineTextAlignment(.center).listRowBackground(Color.clear)
                if store.local(book),let data=try? Data(contentsOf:store.file(book,"manifest")),
                   let m=try? JSONDecoder().decode(Manifest.self,from:data) {
                    Section("Chapters · \(m.chapters.count)") {
                        ForEach(m.chapters) { c in
                            Button { open(false,c) } label: {
                                HStack { Text(c.title); Spacer(); Text(clock(c.end_ms-c.start_ms)).foregroundStyle(.secondary) }
                            }
                        }
                    }
                }
            }.navigationBarTitleDisplayMode(.inline)
        }
    }
}

struct Settings: View {
    @EnvironmentObject var store: Library
    @EnvironmentObject var player: Player
    @Environment(\.dismiss) var dismiss
    @State private var client = ""
    @State private var secret = ""
    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(store.online ? "Connected":"Offline")
                    if let t=store.synced { Text("Synced \(t,style:.relative) ago · \(store.pending) pending") }
                    Button("Sync now") { store.flush() }
                }
                Section("Local storage") {
                    ForEach(store.books.filter(store.local)) { b in
                        HStack {
                            VStack(alignment:.leading) { Text(b.title); Text(store.storage(b)).font(.caption) }
                            Spacer()
                            Button("Remove") { player.remove(b) }.buttonStyle(.bordered)
                        }
                    }
                }
                Section("Playback") { PlaybackMenus(player) }
                Section("Cloudflare Access") {
                    Text("books.christophermeyer.dev").font(.footnote)
                    TextField("Client ID",text:$client).autocorrectionDisabled().textInputAutocapitalization(.never)
                    SecureField("Client secret",text:$secret)
                    Button("Save and share with Watch") {
                        store.configure(client:client,secret:secret)
                        client="";secret=""
                    }.disabled(client.isEmpty || secret.isEmpty)
                    if let error=store.notice { Text(error).foregroundStyle(.orange) }
                }
            }.navigationTitle("Settings").toolbar { Button("Done") { dismiss() } }
        }
    }
}
