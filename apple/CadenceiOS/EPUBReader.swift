import SwiftUI
import ReadiumShared
import ReadiumStreamer
import ReadiumNavigator
import ReadiumAdapterGCDWebServer
import CadenceKit

struct EPUBReader: UIViewControllerRepresentable {
    let url: URL
    let manifest: CadenceKit.Manifest
    let start: Int
    let preferences: Preferences
    let move: (Int)->Void

    func makeUIViewController(context:Context) -> Host {
        let host=Host()
        host.source=self
        return host
    }
    func updateUIViewController(_ uiViewController:Host,context:Context) {}

    final class Host: UIViewController, EPUBNavigatorDelegate {
        var source: EPUBReader!
        var server: GCDHTTPServer?
        var appeared = false
        var lastLocation: String?
        override func viewDidLoad() {
            super.viewDidLoad()
            Task {
                do { try await open() }
                catch { show(error.localizedDescription) }
            }
        }
        func show(_ text:String) {
            let label=UILabel(frame:view.bounds)
            label.numberOfLines=0;label.text=text
            label.autoresizingMask=[.flexibleWidth,.flexibleHeight]
            view.addSubview(label)
        }
        private func open() async throws {
            let client=DefaultHTTPClient()
            let retriever=AssetRetriever(httpClient:client)
            let opener=PublicationOpener(parser:DefaultPublicationParser(
                httpClient:client,assetRetriever:retriever,pdfFactory:DefaultPDFDocumentFactory()))
            guard let file=FileURL(string:source.url.absoluteString) else { throw URLError(.badURL) }
            let asset=try await retriever.retrieve(url:file).get()
            let publication=try await opener.open(asset:asset,allowUserInteraction:false).get()
            let http=GCDHTTPServer(assetRetriever:retriever)
            server=http
            var initial: Locator?
            if let a=source.manifest.sentences[source.start].anchor?.epub,
               let link=publication.readingOrder.first(where:{a.href.hasSuffix($0.href.removingPercentEncoding ?? $0.href)}) {
                initial=try Locator(json:["href":link.href,"type":"application/xhtml+xml",
                    "locations":["progression":a.progression],
                    "text":["highlight":a.quote.exact,"before":a.quote.prefix,"after":a.quote.suffix]] as [String:Any])
            }
            let p=source.preferences
            var settings=EPUBPreferences(fontSize:p.size/18,pageMargins:p.margin/18,
                publisherStyles:false,scroll:p.scroll,theme:p.paper=="Sepia" ? .sepia : (p.light ? .light:.dark))
            settings.fontFamily = try? JSONDecoder().decode(FontFamily.self,from:JSONEncoder().encode(p.font))
            let navigator=try EPUBNavigatorViewController(publication:publication,initialLocation:initial,
                config:.init(preferences:settings),httpServer:http)
            navigator.delegate=self
            addChild(navigator)
            navigator.view.frame=view.bounds
            navigator.view.autoresizingMask=[.flexibleWidth,.flexibleHeight]
            view.addSubview(navigator.view)
            navigator.didMove(toParent:self)
        }
        func navigator(_ navigator: Navigator, presentError error: NavigatorError) { show(String(describing:error)) }
        func navigator(_ navigator: Navigator, locationDidChange locator: Locator) {
            let href=locator.href.string.removingPercentEncoding ?? locator.href.string
            let position=locator.locations.progression ?? 0
            let key=href+String(position)
            guard key != lastLocation else { return }
            lastLocation=key
            guard appeared else { appeared=true;return }
            let candidates=source.manifest.sentences.filter { $0.anchor?.epub?.href.hasSuffix(href) == true }
            if let closest=candidates.min(by:{
                abs(($0.anchor?.epub?.progression ?? 0)-position) < abs(($1.anchor?.epub?.progression ?? 0)-position)
            }) { source.move(closest.id) }
        }
    }
}
