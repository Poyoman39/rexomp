// Draws one rounded tile per harness, <harness>.png in argv[1], from the glyphs of the Rex.app
// bundle argv[0]. A glyph that bundle lacks leaves no file.
ObjC.import("AppKit");

const SIZE = 192;
const MARGIN = 8;
const RADIUS = 40;
const GLYPH = SIZE * 0.58;

const rgb = (r, g, b) => $.NSColor.colorWithSRGBRedGreenBlueAlpha(r, g, b, 1);
const WHITE = rgb(1, 1, 1);
const TILES = {
	omp: { glyph: "omp", back: [rgb(1, 0.24, 0.72), rgb(0.62, 0.16, 1), rgb(0.25, 0.5, 1)], ink: [WHITE] },
	claude: { glyph: "claude", back: [rgb(0.85, 0.47, 0.34)], ink: [WHITE] },
	codex: { glyph: "codex", back: [WHITE], ink: [rgb(0.08, 0.08, 0.08)] },
	agy: { glyph: "antigravity", back: [WHITE], ink: [rgb(0.26, 0.52, 0.96), rgb(0.61, 0.36, 0.9), rgb(0.92, 0.3, 0.4)] },
};

// A gradient needs two colors.
const gradient = colors => $.NSGradient.alloc.initWithColors($(colors.length > 1 ? colors : [colors[0], colors[0]]));

function tint(glyph, ink) {
	const box = $.NSMakeRect(0, 0, GLYPH, GLYPH);
	const image = $.NSImage.alloc.initWithSize($.NSMakeSize(GLYPH, GLYPH));
	image.lockFocus;
	glyph.drawInRect(box);
	$.NSGraphicsContext.currentContext.setCompositingOperation($.NSCompositingOperationSourceIn);
	gradient(ink).drawInRectAngle(box, -90);
	image.unlockFocus;
	return image;
}

function draw(glyph, { back, ink }) {
	const bitmap =
		$.NSBitmapImageRep.alloc.initWithBitmapDataPlanesPixelsWidePixelsHighBitsPerSampleSamplesPerPixelHasAlphaIsPlanarColorSpaceNameBytesPerRowBitsPerPixel(
			null, SIZE, SIZE, 8, 4, true, false, $.NSDeviceRGBColorSpace, 0, 0,
		);
	const side = SIZE - 2 * MARGIN;
	const at = (SIZE - GLYPH) / 2;
	const shape = $.NSBezierPath.bezierPathWithRoundedRectXRadiusYRadius($.NSMakeRect(MARGIN, MARGIN, side, side), RADIUS, RADIUS);
	const inked = tint(glyph, ink);
	$.NSGraphicsContext.saveGraphicsState;
	$.NSGraphicsContext.setCurrentContext($.NSGraphicsContext.graphicsContextWithBitmapImageRep(bitmap));
	gradient(back).drawInBezierPathAngle(shape, -60);
	inked.drawInRect($.NSMakeRect(at, at, GLYPH, GLYPH));
	$.NSGraphicsContext.restoreGraphicsState;
	return bitmap.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $({}));
}

function run([bundlePath, out]) {
	const bundle = $.NSBundle.bundleWithPath(bundlePath);
	if (bundle.isNil()) throw new Error(`no bundle ${bundlePath}`);
	for (const [harness, tile] of Object.entries(TILES)) {
		const glyph = bundle.imageForResource(`block-glyph-${tile.glyph}`);
		if (!glyph.isNil() && !draw(glyph, tile).writeToFileAtomically(`${out}/${harness}.png`, true)) {
			throw new Error(`cannot write ${out}`);
		}
	}
}
