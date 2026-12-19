#!/usr/bin/env swift
// Crop a browser capture to the top-left 1968x1290 screenshot frame.
// `sips -c` center-crops even with `--cropOffset 0 0`, so this keeps the origin.

import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let width = 1968
let height = 1290

guard CommandLine.arguments.count == 3 else {
    fputs("usage: crop-shot.swift INPUT.png OUTPUT.png\n", stderr)
    exit(2)
}

let sourcePath = CommandLine.arguments[1]
let destinationPath = CommandLine.arguments[2]
let sourceURL = URL(fileURLWithPath: sourcePath)
let destinationURL = URL(fileURLWithPath: destinationPath)

guard let source = CGImageSourceCreateWithURL(sourceURL as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
else {
    fputs("could not read \(sourcePath)\n", stderr)
    exit(1)
}

guard image.width >= width, image.height >= height else {
    fputs("\(sourcePath) is \(image.width)x\(image.height), smaller than \(width)x\(height)\n", stderr)
    exit(1)
}

guard let cropped = image.cropping(to: CGRect(x: 0, y: 0, width: width, height: height)) else {
    fputs("could not crop \(sourcePath)\n", stderr)
    exit(1)
}

try FileManager.default.createDirectory(
    at: destinationURL.deletingLastPathComponent(),
    withIntermediateDirectories: true
)

guard let destination = CGImageDestinationCreateWithURL(
    destinationURL as CFURL,
    UTType.png.identifier as CFString,
    1,
    nil
) else {
    fputs("could not write \(destinationPath)\n", stderr)
    exit(1)
}

CGImageDestinationAddImage(destination, cropped, nil)
guard CGImageDestinationFinalize(destination) else {
    fputs("could not write \(destinationPath)\n", stderr)
    exit(1)
}

print("\(destinationPath) \(width)x\(height)")
