import SwiftUI
import AVFoundation
import MediaPlayer
#if os(watchOS)
import WatchKit
import WidgetKit
#else
import UIKit
#endif

@MainActor public final class Player: ObservableObject {
    public let library: Library
    @Published public private(set) var book: Book?
    @Published public private(set) var manifest: Manifest?
    @Published public private(set) var ms = 0
    @Published public private(set) var sid = 0
    @Published public private(set) var playing = false
    @Published public var reading = false
    @Published public var sleep = 0
    @Published public var rate: Float = UserDefaults.standard.object(forKey:"speed") as? Float ?? 1 {
        didSet {
            UserDefaults.standard.set(rate,forKey:"speed")
            if playing { engine.rate = rate }
            publish()
        }
    }
    public var chapter: Chapter? {
        guard let m = manifest, m.sentences.indices.contains(sid) else { return nil }
        return m.chapters[m.sentences[sid].chapter_index]
    }
    private let engine = AVPlayer()
    private var observer: Any?
    private var tokens: [NSObjectProtocol] = []
    private var sleepTask: Task<Void,Never>?
    private var lastSaved = 0
    private var interrupted = false
    private var seeking = false
    private var generation = 0
    private var artwork: MPMediaItemArtwork?
    private var activated = false

    public init(library:Library) {
        self.library = library
        observer = engine.addPeriodicTimeObserver(forInterval:CMTime(value:1,timescale:10),queue:.main) { [weak self] time in
            Task { @MainActor in self?.tick(time) }
        }
        let center = MPRemoteCommandCenter.shared()
        center.playCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.play() }; return .success
        }
        center.pauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.pause() }; return .success
        }
        center.togglePlayPauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.toggle() }; return .success
        }
        for (command,amount) in [(center.skipBackwardCommand,-15),(center.skipForwardCommand,15)] {
            command.preferredIntervals = [15]
            command.addTarget { [weak self] _ in
                Task { @MainActor in self?.skip(amount) }; return .success
            }
        }
        center.changePlaybackPositionCommand.addTarget { [weak self] e in
            guard let pos = e as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            let target = Int(pos.positionTime*1000)
            Task { @MainActor in self?.seek(target) }
            return .success
        }
        let nc = NotificationCenter.default
        tokens.append(nc.addObserver(forName:.AVPlayerItemDidPlayToEndTime,object:nil,queue:.main) { [weak self] _ in
            Task { @MainActor in self?.pause() }
        })
        tokens.append(nc.addObserver(forName:AVAudioSession.interruptionNotification,object:nil,queue:.main) { [weak self] n in
            let type = n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            let options = n.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
            Task { @MainActor in
                guard let self else { return }
                if type == AVAudioSession.InterruptionType.began.rawValue {
                    self.interrupted = self.playing
                    self.pause()
                } else if self.interrupted && AVAudioSession.InterruptionOptions(rawValue:options).contains(.shouldResume) {
                    self.interrupted = false
                    self.play()
                }
            }
        })
        tokens.append(nc.addObserver(forName:AVAudioSession.routeChangeNotification,object:nil,queue:.main) { [weak self] n in
            if (n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt) == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue {
                Task { @MainActor in self?.pause() }
            }
        })
    }

    public func open(_ b: Book, reading:Bool = false) {
        guard library.local(b) else { library.download(b); return }
        do {
            let bytes = try Data(contentsOf:library.file(b,"manifest"))
            let m = try JSONDecoder().decode(Manifest.self,from:bytes)
            guard !m.sentences.isEmpty,!m.chapters.isEmpty else { throw URLError(.cannotDecodeContentData) }
            if playing { pause() }
            setSleep(0)
            book = b
            manifest = m
            self.reading = reading
            engine.replaceCurrentItem(with:AVPlayerItem(url:library.file(b,"audio")))
            artwork = nil
            if let image = UIImage(contentsOfFile:library.coverURL(b).path) {
                artwork = MPMediaItemArtwork(boundsSize:image.size) { _ in image }
            }
            let p = library.position(b)
            let sentence = min(max(0,p?.sentence_id ?? 0),m.sentences.count-1)
            let saved = p?.audio_offset_ms ?? 0
            let start = m.offset(sentence: sentence, milliseconds: saved)
            seek(start,save:false,sentence:sentence)
            library.lastBookID = b.id
            widget()
        } catch { library.notice = error.localizedDescription }
    }
    public func remove(_ b:Book) {
        if book?.id == b.id {
            pause()
            engine.replaceCurrentItem(with:nil)
            book = nil
            manifest = nil
            MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        }
        library.remove(b)
    }
    public func toggle() { if playing { pause() } else { play() } }
    public func play() {
        guard book != nil else { return }
        reading = false
        activated = true
        Task {
            do {
                let session = AVAudioSession.sharedInstance()
                #if os(watchOS)
                try session.setCategory(.playback,mode:.spokenAudio,policy:.longFormAudio,options:[])
                guard try await session.activate(options:[]) else { return }
                #else
                try session.setCategory(.playback,mode:.spokenAudio)
                try session.setActive(true)
                #endif
                guard activated else { return }
                if ms >= (manifest?.duration_ms ?? 0) { seek(0) }
                engine.playImmediately(atRate:rate)
                playing = true
                publish()
            } catch { library.notice = error.localizedDescription }
        }
    }
    public func pause() {
        activated = false
        engine.pause()
        if playing { commit() }
        playing = false
        if let book { library.relayPosition(book) }
        publish()
        widget()
    }
    public func skip(_ seconds:Int) { seek(ms+seconds*1000) }
    public func go(_ id:Int) {
        guard let m = manifest, m.sentences.indices.contains(id) else { return }
        seek(m.sentences[id].start_ms,sentence:id)
    }
    public func seek(_ value:Int,save:Bool = true,sentence:Int? = nil) {
        guard let m = manifest else { return }
        ms = min(max(value,0),m.duration_ms)
        sid = min(max(0,sentence ?? m.at(ms)),m.sentences.count-1)
        lastSaved = ms
        seeking = true
        generation += 1
        let target = generation
        engine.seek(to:CMTime(value:Int64(ms),timescale:1000),toleranceBefore:.zero,toleranceAfter:.zero) { [weak self] _ in
            Task { @MainActor in if self?.generation == target { self?.seeking = false } }
        }
        if save { commit() }
        publish()
    }
    public func setSleep(_ minutes:Int) {
        sleepTask?.cancel()
        sleep = minutes
        if minutes > 0 {
            sleepTask = Task { [weak self] in
                do { try await Task.sleep(for:.seconds(minutes*60)) } catch { return }
                self?.pause()
                self?.sleep = 0
            }
        }
    }
    private func tick(_ t:CMTime) {
        guard playing,!seeking,t.seconds.isFinite,let m = manifest else { return }
        let pos = Int(t.seconds*1000)
        if sleep == -1,let chapter,pos >= chapter.end_ms {
            sleep = 0
            pause()
            seek(chapter.end_ms)
            return
        }
        ms = min(max(0,pos),m.duration_ms)
        let i = m.at(ms)
        if i != sid { sid = i; publish() }
        if abs(ms-lastSaved)>=2000 { commit() }
    }
    private func commit() {
        guard let book,let m = manifest else { return }
        lastSaved = ms
        library.save(book,m.sentences[sid],ms:ms,mode:reading ? "reading":"listening")
    }
    private func publish() {
        guard let book,let m = manifest else { return }
        var info: [String:Any] = [
            MPMediaItemPropertyTitle:book.title,
            MPMediaItemPropertyArtist:chapter?.title ?? book.author,
            MPMediaItemPropertyPlaybackDuration:Double(m.duration_ms)/1000,
            MPNowPlayingInfoPropertyElapsedPlaybackTime:Double(ms)/1000,
            MPNowPlayingInfoPropertyPlaybackRate:playing ? rate : 0
        ]
        info[MPMediaItemPropertyArtwork] = artwork
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
    }
    private func widget() {
        #if os(watchOS)
        guard !Endpoint.current.isFixture else { return }
        let store = UserDefaults(suiteName:"group.dev.christophermeyer.cadence")
        store?.set(book?.title,forKey:"title")
        store?.set(chapter?.title,forKey:"chapter")
        store?.set(Double(ms)/Double(max(1,manifest?.duration_ms ?? 1)),forKey:"fraction")
        WidgetCenter.shared.reloadAllTimelines()
        #endif
    }
}

public struct PlaybackMenus: View {
    @ObservedObject var player: Player
    public init(_ player:Player) { self.player = player }
    @State private var showingSpeed = false
    @State private var showingTimer = false
    public var body: some View {
        HStack {
            Button("\(player.rate.formatted())×") { showingSpeed=true }
                .confirmationDialog("Speed",isPresented:$showingSpeed) {
                    ForEach([Float(0.75),1,1.25,1.5,1.75,2,2.5,3],id:\.self) { speed in
                        Button("\(speed.formatted())×") { player.rate = speed }
                    }
                }
            Spacer()
            Button { showingTimer=true } label: {
                Label(player.sleep == 0 ? "Off" : player.sleep < 0 ? "Chapter":"\(player.sleep)m",systemImage:"moon.zzz.fill")
            }.confirmationDialog("Sleep timer",isPresented:$showingTimer) {
                Button("Off") { player.setSleep(0) }
                ForEach([15,30,45,60],id:\.self) { n in Button("\(n) min") { player.setSleep(n) } }
                Button("End of chapter") { player.setSleep(-1) }
            }
        }.font(.caption).buttonStyle(.bordered)
    }
}
