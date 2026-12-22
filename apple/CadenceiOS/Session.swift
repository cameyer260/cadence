import SwiftUI
import CadenceKit

struct Session: View {
    @Environment(\.dismiss) var dismiss
    @EnvironmentObject var store: Library
    @EnvironmentObject var player: Player
    @State private var contents = false
    @State private var appearance = false
    @State private var reflow = false
    @State private var section = 0
    @State private var anchor = UUID()
    @AppStorage("paper") var paper = "Sepia"
    @AppStorage("typeface") var typeface = "Georgia"
    @AppStorage("size") var size = 20.0
    @AppStorage("margin") var margin = 18.0
    @AppStorage("scroll") var scroll = true
    var prefs: Preferences { Preferences(paper:paper,font:typeface,size:size,margin:margin,scroll:scroll) }
    var body: some View {
        if let book=player.book,let m=player.manifest,let chapter=player.chapter {
            let marked = store.bookmarks(book).first { $0.sentence_id==player.sid }
            VStack(spacing:10) {
                HStack {
                    Button("Library",systemImage:"chevron.down") { dismiss() }
                    Spacer()
                    Picker("Mode",selection:Binding(get:{player.reading},set:{ value in
                        player.pause(); player.reading=value;store.flush()
                    })) {
                        Label("Listening",systemImage:"headphones").tag(false)
                        Label("Reading",systemImage:"book").tag(true)
                    }.pickerStyle(.segmented).frame(maxWidth:220).accessibilityIdentifier("mode")
                    Spacer()
                    if player.reading {
                        Button("Type",systemImage:"textformat") { appearance=true }
                    }
                    Button("Bookmark",systemImage:marked==nil ? "bookmark":"bookmark.fill") {
                        store.save(book,m.sentences[player.sid],ms:player.ms,mode:player.reading ? "reading":"listening",bookmark:true,removing:marked)
                    }.accessibilityIdentifier("bookmark").accessibilityAddTraits(marked==nil ? []:.isSelected)
                    Button("Contents",systemImage:"list.bullet") { contents=true }
                }.labelStyle(.iconOnly).padding(.horizontal)
                Text(book.title+" · "+chapter.title).font(.caption).lineLimit(1).foregroundStyle(.secondary)
                if player.reading {
                    Group {
                        if book.format=="epub" {
                            EPUBReader(url:store.file(book,"source"),manifest:m,start:player.sid,preferences:prefs,move:move)
                        } else if book.format=="pdf" && !reflow {
                            PDFReader(url:store.file(book,"source"),manifest:m,start:player.sid,move:move)
                        } else if book.format=="pdf" {
                            Transcript(m:m,listening:false,prefs:prefs)
                        } else {
                            HTMLReader(url:store.file(book,"rendered"),start:player.sid,preferences:prefs,move:move)
                        }
                    }.id(anchor)
                    HStack {
                        if book.format=="pdf" { Button(reflow ? "PDF":"Reflow") { reflow.toggle() } }
                        ProgressView(value:Double(player.sid+1),total:Double(m.sentences.count))
                        Text("\((player.sid+1)*100/m.sentences.count)%").accessibilityIdentifier("readingProgress")
                    }.font(.caption).padding(.horizontal)
                } else {
                    Transcript(m:m,listening:true,prefs:prefs)
                    VStack(spacing:8) {
                        // Scrubbing moves the playhead. Releasing the thumb records one position.
                        Slider(value:Binding(get:{Double(player.ms)},set:{player.seek(Int($0),save:false)}),
                               in:0...Double(max(1,m.duration_ms)),
                               onEditingChanged:{ editing in if !editing { player.seek(player.ms) } })
                            .accessibilityIdentifier("position")
                        HStack {
                            Text(clock(player.ms)).accessibilityIdentifier("elapsed")
                            Spacer()
                            Text("−"+clock(m.duration_ms-player.ms)).accessibilityIdentifier("remaining")
                        }
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        HStack(spacing:40) {
                            Button("Back",systemImage:"gobackward.15") { player.skip(-15) }
                            Button("Play or pause",systemImage:player.playing ? "pause.circle.fill":"play.circle.fill") { player.toggle() }
                                .font(.system(size:62)).foregroundStyle(.orange)
                                .accessibilityIdentifier("play").accessibilityValue(player.playing ? "Playing":"Paused")
                            Button("Forward",systemImage:"goforward.15") { player.skip(15) }
                        }.font(.title).labelStyle(.iconOnly).tint(.primary)
                        PlaybackMenus(player)
                    }.padding().background(.thinMaterial,in:.rect(cornerRadius:24)).padding(.horizontal,6)
                }
            }.padding(.vertical,8)
            .background((player.reading ? Color(hex:prefs.background):Color(red:0.07,green:0.067,blue:0.06)).ignoresSafeArea())
            .environment(\.colorScheme,player.reading && prefs.light ? .light:.dark)
            .preferredColorScheme(player.reading && prefs.light ? .light:.dark)
            .sheet(isPresented:$appearance,onDismiss:{anchor=UUID()}) {
                Form {
                    Picker("Paper",selection:$paper) { ForEach(["Sepia","Light","Dark","OLED"],id:\.self){Text($0)} }
                    Picker("Typeface",selection:$typeface) { ForEach(["Georgia","Helvetica","Courier"],id:\.self){Text($0)} }
                    LabeledContent("Size") { Slider(value:$size,in:14...36) }
                    LabeledContent("Margins") { Slider(value:$margin,in:4...48) }
                    Toggle("Scroll EPUB",isOn:$scroll)
                }.presentationDetents([.medium])
            }
            .sheet(isPresented:$contents) {
                NavigationStack {
                    List {
                        Picker("Contents",selection:$section) {
                            Text("Chapters").tag(0); Text("Bookmarks").tag(1); Text("Books").tag(2)
                        }.pickerStyle(.segmented)
                        if section==0 {
                            ForEach(m.chapters) { c in Button(c.title) { jump(c.sentence_start) } }
                        } else if section==1 {
                            ForEach(store.bookmarks(book)) { e in
                                Button(e.label ?? clock(e.audio_offset_ms)) {
                                    let ms = m.offset(sentence:e.sentence_id,milliseconds:e.audio_offset_ms)
                                    player.seek(ms,sentence:e.sentence_id)
                                    anchor=UUID();contents=false
                                }.swipeActions {
                                    Button("Delete",role:.destructive) {
                                        guard m.sentences.indices.contains(e.sentence_id) else { return }
                                        store.save(book,m.sentences[e.sentence_id],ms:e.audio_offset_ms,mode:e.last_mode,bookmark:true,removing:e)
                                    }
                                }
                            }
                        } else {
                            ForEach(store.books.filter(store.local)) { b in
                                Button(b.title) { player.open(b,reading:player.reading);anchor=UUID();contents=false }
                            }
                        }
                    }.navigationTitle(book.title).navigationBarTitleDisplayMode(.inline)
                        .toolbar { Button("Done") { contents=false } }
                }
            }
        } else { Button("Back to Library") { dismiss() } }
    }
    func jump(_ id:Int) { player.go(id);anchor=UUID();contents=false }
    func move(_ id:Int) { if id != player.sid && player.reading { player.go(id) } }
}

struct Transcript: View {
    @EnvironmentObject var player: Player
    let m: Manifest
    let listening: Bool
    let prefs: Preferences
    @State private var follow = true
    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment:.leading,spacing:5) {
                    ForEach(m.sentences) { line in
                        Button { player.go(line.id);follow=true } label: {
                            Text(line.text).multilineTextAlignment(.leading)
                                .font(.custom(listening ? "Georgia":prefs.font,size:listening ? 19:prefs.size))
                                .lineSpacing(5).padding(.vertical,3).padding(.horizontal,6)
                                .background(listening && player.sid==line.id ? Color.orange.opacity(0.19):Color.clear)
                                .overlay(alignment:.leading) {
                                    if listening && player.sid==line.id { Rectangle().fill(.orange).frame(width:2) }
                                }
                        }.buttonStyle(.plain).id(line.id).accessibilityIdentifier("sentence")
                        .accessibilityAddTraits(listening && player.sid==line.id ? .isSelected:[])
                    }
                }.padding(.horizontal,listening ? 15:prefs.margin)
            }.simultaneousGesture(DragGesture().onChanged { _ in follow=false })
            .onAppear { proxy.scrollTo(player.sid,anchor:.center) }
            .onChange(of:player.sid) { _,id in
                if follow { withAnimation { proxy.scrollTo(id,anchor:.center) } }
            }
            .overlay(alignment:.bottom) {
                if !follow && listening {
                    Button("Jump to playing") { follow=true;proxy.scrollTo(player.sid,anchor:.center) }
                        .buttonStyle(.borderedProminent).buttonBorderShape(.capsule)
                }
            }
        }
    }
}
