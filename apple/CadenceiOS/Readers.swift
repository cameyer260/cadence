import SwiftUI
import CadenceKit
import WebKit
import PDFKit

struct Preferences {
    let paper, font: String
    let size, margin: Double
    let scroll: Bool
    var light: Bool { paper == "Light" || paper == "Sepia" }
    var background: String {
        switch paper {
        case "Light": return "ffffff"
        case "Sepia": return "f6edd9"
        case "Dark": return "201e1c"
        default: return "000000"
        }
    }
}
extension Color {
    init(hex:String) {
        let rgb = Int(hex,radix:16) ?? 0
        self.init(red:Double(rgb>>16)/255,green:Double((rgb>>8)&255)/255,blue:Double(rgb&255)/255)
    }
}

struct HTMLReader: UIViewRepresentable {
    let url: URL
    let start: Int
    let preferences: Preferences
    let move: (Int)->Void

    final class Handler: NSObject, WKScriptMessageHandler {
        let move: (Int)->Void
        init(_ move:@escaping (Int)->Void) { self.move=move }
        func userContentController(_ controller:WKUserContentController,didReceive message:WKScriptMessage) {
            if let id=message.body as? Int { move(id) }
        }
    }
    func makeCoordinator() -> Handler { Handler(move) }
    func makeUIView(context:Context) -> WKWebView {
        let config=WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.add(context.coordinator,name:"position")
        let view=WKWebView(frame:.zero,configuration:config)
        view.isOpaque=false
        let content=(try? String(contentsOf:url,encoding:.utf8)) ?? "Missing book text"
        let p=preferences
        view.loadHTMLString("""
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
        <style>body{background:#\(p.background);color:#\(p.light ? "2b241e":"eee6de");
        font:\(p.size)px/1.65 \(p.font);margin:\(p.margin)px}pre{white-space:pre-wrap}td{border:1px solid;padding:5px}</style>
        \(content)
        <script>
        const lines=Array.from(document.querySelectorAll('[data-sid]'));
        document.getElementById('s\(start)')?.scrollIntoView({block:'center'});
        function send(node){if(node)webkit.messageHandlers.position.postMessage(Number(node.id.slice(1)))}
        let touched=false, timer;
        addEventListener('touchstart',()=>touched=true);
        addEventListener('click',e=>send(e.target.closest('[data-sid]')));
        addEventListener('scroll',()=>{
          if(!touched)return;
          clearTimeout(timer);
          timer=setTimeout(()=>send(lines.find(x=>x.getBoundingClientRect().bottom>10)),200);
        });
        </script>
        """,baseURL:nil)
        return view
    }
    func updateUIView(_ uiView:WKWebView,context:Context) {}
}

final class TouchObserver: UIGestureRecognizer {
    var onTouch: (() -> Void)?
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        onTouch?()
        state = .failed
    }
    static func attach(to view: UIView, onTouch: @escaping () -> Void) {
        let observer = TouchObserver()
        observer.onTouch = onTouch
        observer.cancelsTouchesInView = false
        observer.delaysTouchesBegan = false
        observer.delaysTouchesEnded = false
        view.addGestureRecognizer(observer)
    }
}

struct PDFReader: View {
    let url:URL
    let manifest:Manifest
    let start:Int
    let move:(Int)->Void
    @State private var view = PDFView()
    @State private var number = 1
    @State private var total = 1
    @State private var outline = [PDFOutline]()
    @State private var interacted = false
    var body: some View {
        VStack {
            PDFHost(view:view) { interacted = true }
            HStack {
                Button("Previous",systemImage:"chevron.left") { interacted = true; view.goToPreviousPage(nil) }
                Slider(value:Binding(get:{Double(number)},set:{ n in
                    interacted = true
                    if let page=view.document?.page(at:Int(n)-1) { view.go(to:page) }
                }),in:1...Double(max(2,total)),step:1).disabled(total<=1)
                Text("\(number)/\(total)").font(.caption).accessibilityIdentifier("pdfPage")
                if !outline.isEmpty {
                    Menu("Outline",systemImage:"list.bullet") {
                        ForEach(outline.indices,id:\.self) { i in
                            Button(outline[i].label ?? "Section") {
                                interacted = true
                                if let dest=outline[i].destination { view.go(to:dest) }
                                else if let action=outline[i].action { view.perform(action) }
                            }
                        }
                    }
                }
                Button("Next",systemImage:"chevron.right") { interacted = true; view.goToNextPage(nil) }
            }.labelStyle(.iconOnly).padding(.horizontal)
        }
        .onAppear {
            guard view.document == nil, let doc=PDFDocument(url:url) else { return }
            total=doc.pageCount
            if let root=doc.outlineRoot { outline=(0..<root.numberOfChildren).compactMap { root.child(at:$0) } }
            view.document=doc;view.autoScales=true
            view.displayMode = .singlePageContinuous
            guard manifest.sentences.indices.contains(start),let a=manifest.sentences[start].anchor?.pdf,
                  a.bbox.count == 4,let page=doc.page(at:a.page_number-1) else { return }
            number=a.page_number
            // pdftotext -bbox-layout measures fractions of the media box from its top-left corner.
            let r=page.bounds(for:.mediaBox), b=a.bbox.map { CGFloat($0) }
            let area=CGRect(x:r.minX+b[0]*r.width,y:r.minY+(1-b[3])*r.height,
                            width:(b[2]-b[0])*r.width,height:(b[3]-b[1])*r.height)
            let topY=min(r.maxY,area.maxY+r.height*0.12)
            let dest=PDFDestination(page:page,at:CGPoint(x:r.minX,y:topY))
            view.go(to:dest)
            DispatchQueue.main.asyncAfter(deadline:.now()+0.15) {
                guard !interacted else { return }
                view.go(to:dest)
                number=a.page_number
            }
            let flash=PDFAnnotation(bounds:area,forType:.square,withProperties:nil)
            flash.color = .systemOrange
            flash.interiorColor = UIColor.systemOrange.withAlphaComponent(0.15)
            page.addAnnotation(flash)
            DispatchQueue.main.asyncAfter(deadline:.now()+1.5) { page.removeAnnotation(flash) }
        }
        .onReceive(NotificationCenter.default.publisher(for:.PDFViewPageChanged,object:view)) { _ in
            guard view.window != nil,let page=view.currentPage,let doc=view.document else { return }
            let n=doc.index(for:page)+1
            guard n != number else { return }
            number=n
            guard interacted else { return }
            if let line=manifest.sentences.first(where:{($0.anchor?.pdf?.page_number ?? 0)>=n}) { move(line.id) }
        }
    }
}
private struct PDFHost: UIViewRepresentable {
    let view:PDFView
    let onTouch:()->Void
    func makeUIView(context:Context)->PDFView {
        TouchObserver.attach(to:view,onTouch:onTouch)
        return view
    }
    func updateUIView(_ uiView:PDFView,context:Context) {}
}
