// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "CadenceKit",
    platforms: [.iOS(.v17), .watchOS(.v10)],
    products: [.library(name: "CadenceKit", targets: ["CadenceKit"])],
    dependencies: [.package(url: "https://github.com/groue/GRDB.swift.git", from: "7.0.0")],
    targets: [
        .target(name: "CadenceKit", dependencies: [.product(name: "GRDB", package: "GRDB.swift")]),
        .testTarget(name: "CadenceKitTests", dependencies: ["CadenceKit"])
    ]
)
