// osascript -l JavaScript pages.js <PDF> <나올 폴더> <최대 쪽수>
ObjC.import('AppKit');
ObjC.import('Quartz');
function run(argv) {
    const [pdf, out, max] = argv;
    const doc = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(pdf));
    if (doc.isNil()) throw new Error('PDF를 열 수 없습니다.');
    const total = Number(doc.pageCount);
    const count = Math.min(total, Number(max));
    for (let i = 0; i < count; i++) {
        const page = doc.pageAtIndex(i);
        const box = page.boundsForBox($.kPDFDisplayBoxCropBox);
        const turned = Math.abs(Number(page.rotation)) % 180 === 90;
        const wide = turned ? box.size.height : box.size.width;
        const tall = turned ? box.size.width : box.size.height;
        const width = 1100;
        const height = Math.max(1, Math.round((width * tall) / wide));
        const picture = page.thumbnailOfSizeForBox($.NSMakeSize(width, height), $.kPDFDisplayBoxCropBox);
        const bitmap = $.NSBitmapImageRep.imageRepWithData(picture.TIFFRepresentation);
        const png = bitmap.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $());
        if (!png.writeToFileAtomically(`${out}/p${i}.png`, true)) throw new Error('쪽 그림을 저장할 수 없습니다.');
    }
    $(`${count} ${total}`).writeToFileAtomicallyEncodingError(`${out}/pages.txt`, true, $.NSUTF8StringEncoding, $());
}
