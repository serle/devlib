// One picture of text: every pixel looks up its cell's character in the font.
// Built into draw.ptx by:
//   nvcc -ptx -O3 -arch=sm_52 draw.cu -o draw.ptx   (the .version line is nvcc's)
typedef unsigned int u32;
typedef unsigned char u8;

#define CELL_WIDTH 12
#define CELL_HEIGHT 20

#define GROUND 0x00101418u

// A cell is the character, then its ink (0 plain, 1 up, 2 down), then how bright its ground is. Each
// dot of a cell is `zoom` by `zoom` pixels; the cells begin at `left`, `top`, with bare ground round
// them.
extern "C" __global__ void draw(u32 *out, u32 width, u32 height, const u32 *cells, u32 columns, u32 rows,
                                u32 zoom, u32 left, u32 top, const u8 *font)
{
    u32 x = blockIdx.x * blockDim.x + threadIdx.x;
    u32 y = blockIdx.y * blockDim.y + threadIdx.y;
    if (x >= width || y >= height) return;
    u32 across = (x - left) / zoom, down = (y - top) / zoom;
    u32 column = across / CELL_WIDTH, row = down / CELL_HEIGHT;
    u32 pixel = GROUND;
    if (x >= left && y >= top && column < columns && row < rows) {
        u32 cell = cells[row * columns + column];
        // The glyph is 5 by 7, each of its dots 2 by 2, 1 from the cell's left and 3 from its top.
        u32 dx = (across % CELL_WIDTH - 1u) / 2u, dy = (down % CELL_HEIGHT - 3u) / 2u;
        bool dot = dx < 5u && dy < 7u && ((font[(cell & 127u) * 8u + dy] >> (4u - dx)) & 1u);
        u32 heat = (cell >> 16) & 255u, tone = (cell >> 8) & 255u;
        u32 ground = tone == 1u ? (heat / 2u) << 8 : tone == 2u ? (heat / 2u) << 16 : 0u;
        u32 ink = tone == 1u ? 0x0080ff80u : tone == 2u ? 0x00ff9080u : 0x00d0d0d0u;
        pixel = dot ? ink : GROUND + ground;
    }
    out[y * width + x] = pixel;
}
