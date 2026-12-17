// One page, no document handles, file decoders, network clients or temp images.
#include <tesseract/baseapi.h>
#include <tesseract/resultiterator.h>
#include <leptonica/allheaders.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fcntl.h>
#include <io.h>
#include <memory>
#include <string>
#include <vector>

static bool word32(uint32_t n){return fwrite(&n,sizeof n,1,stdout)==1;}
struct Word {uint32_t line;int l,t,r,b;std::string text;};
// LSTM sometimes assigns the entire connected source word (a complete Han
// line) to its first recognised fragment. Repair *only* substantial overlaps
// with the immediately following fragment. Prefer the actual inter-glyph
// white valley near the expected fullwidth boundary; never cross its neighbour.
static void split_overlaps(std::vector<Word>& words,const std::vector<uint8_t>& image,uint32_t width){
    for(size_t i=1;i<words.size();++i){
        auto& a=words[i-1];auto& b=words[i];int h=a.b-a.t;
        if(a.line!=b.line || b.l<=a.l || a.r<=b.l+std::max(4,h/4) ||
           std::none_of(a.text.begin(),a.text.end(),[](unsigned char c){return c>=0x80;}) ||
           std::min(a.b,b.b)-std::max(a.t,b.t)<h/2)continue;
        auto count=std::count_if(a.text.begin(),a.text.end(),[](unsigned char c){return (c&0xc0)!=0x80;});
        int nominal=std::min(b.l,a.l+int(std::min<ptrdiff_t>(count,128)*h*1.04));
        int radius=std::min(72,std::max(3,h/3)), split=b.l;
        int best=radius+1;
        for(int x=std::max(a.l+1,nominal-radius);x<=std::min(b.l,nominal+radius);++x){
            bool gap=true;
            for(int y=a.t;y<a.b;++y){if(image[size_t(y)*width+x]<176){gap=false;break;}}
            if(gap && std::abs(x-nominal)<best){split=x;best=std::abs(x-nominal);}
        }
        a.r=split;b.l=split;
    }
    // Some synthetic LSTM boxes include ascender/descender space far outside
    // the glyph. Fit to visible ink if the box has measurable dark text.
    // A scan on dark paper or very faint ink keeps Tesseract's original box.
    size_t budget=4*image.size();
    for(auto& w:words){
        size_t area=size_t(w.r-w.l)*(w.b-w.t);
        if(area>budget)continue;
        budget-=area;
        int l=w.r,t=w.b,r=w.l,b=w.t;size_t ink=0;
        for(int y=w.t;y<w.b;++y)for(int x=w.l;x<w.r;++x)if(image[size_t(y)*width+x]<176){
            l=std::min(l,x);t=std::min(t,y);r=std::max(r,x+1);b=std::max(b,y+1);++ink;
        }
        // A fullwidth punctuation mark sometimes gets an ASCII label whose
        // model box sits in the EMPTY half of the em cell. Locate its nearest
        // narrow visible component, without borrowing a neighbouring glyph.
        const std::string punctuation="|:|;|.|,|!|?|，|。|：|；|！|？|、|";
        if(!ink && punctuation.find("|"+w.text+"|")!=std::string::npos){
            int h=w.b-w.t,mid=(w.l+w.r)/2;
            int from=std::max(0,w.l-h/2),to=std::min(static_cast<int>(width),w.r+h/2);
            int best=h+1,run=-1,top=w.b,bottom=w.t;
            for(int x=from;x<=to;++x){
                int ct=w.b,cb=w.t;
                if(x<to)for(int y=w.t;y<w.b;++y)if(image[size_t(y)*width+x]<176){ct=std::min(ct,y);cb=y+1;}
                if(cb>ct){
                    if(run<0){run=x;top=ct;bottom=cb;}
                    top=std::min(top,ct);bottom=std::max(bottom,cb);
                }else if(run>=0){
                    int distance=std::abs((run+x)/2-mid);
                    if(run>from && x<to && x-run<=std::max(4,h/3) && distance<best){
                        l=run;r=x;t=top;b=bottom;best=distance;
                    }
                    run=-1;
                }
            }
            if(best<=h){w.l=l;w.r=r;w.t=t;w.b=b;}
            continue;
        }
        if(ink>=std::max<size_t>(1,area/1000) && ink<area*3/4){
            w.l=std::max(w.l,l-1);w.t=std::max(w.t,t-1);w.r=std::min(w.r,r+1);w.b=std::min(w.b,b+1);
        }
    }
}
static int recognize(int argc,char** argv){
    if(argc!=2 || (strcmp(argv[1],"en") && strcmp(argv[1],"zh")))return 2;
    bool chinese=strcmp(argv[1],"zh")==0;
    _setmode(_fileno(stdin),_O_BINARY);_setmode(_fileno(stdout),_O_BINARY);
    uint32_t wh[2]={};
    if(fread(wh,sizeof(uint32_t),2,stdin)!=2 || !wh[0] || !wh[1] ||
       wh[0]>4096 || wh[1]>4096 || wh[0]*wh[1]>12000000)return 4;
    std::vector<uint8_t> page(wh[0]*wh[1]);
    if(fread(page.data(),1,page.size(),stdin)!=page.size() || fgetc(stdin)!=EOF)return 4;
    // Working directory is the explicitly selected package folder. A relative
    // ASCII path also lets Tesseract open models under Unicode Windows paths.
    if(!std::filesystem::is_regular_file("tessdata/eng.traineddata") ||
       (chinese && !std::filesystem::is_regular_file("tessdata/chi_sim.traineddata")))return 3;
    tesseract::TessBaseAPI api;
    if(api.Init("tessdata",chinese?"chi_sim+eng":"eng",tesseract::OEM_LSTM_ONLY))return 3;
    std::vector<std::string> loaded;api.GetLoadedLanguagesAsVector(&loaded);
    auto missing=[&](const char* lang){return std::find(loaded.begin(),loaded.end(),lang)==loaded.end();};
    if(missing("eng") || (chinese && missing("chi_sim")))return 3;
    api.SetPageSegMode(tesseract::PSM_AUTO);
    api.SetImage(page.data(),static_cast<int>(wh[0]),static_cast<int>(wh[1]),1,static_cast<int>(wh[0]));
    api.SetSourceResolution(300);
    // Very large print yields poorer LSTM segmentation (not more detail).
    // Estimate line height from the bitmap's real layout, not page dimensions.
    // Preserve small print on mixed-size sheets. Native Leptonica performs
    // area-averaged downsampling; all returned boxes are mapped back below.
    int scanw=static_cast<int>(wh[0]),scanh=static_cast<int>(wh[1]);
    std::vector<int> heights;
    {
        std::unique_ptr<tesseract::PageIterator> layout(api.AnalyseLayout());
        if(layout)do{
            int l,t,r,b;
            if(layout->BoundingBox(tesseract::RIL_TEXTLINE,&l,&t,&r,&b) && b-t>=9 && r-l>=b-t &&
               layout->BlockType()<=tesseract::PT_CAPTION_TEXT)heights.push_back(b-t);
        }while(layout->Next(tesseract::RIL_TEXTLINE));
    }
    if(!heights.empty()){
        std::sort(heights.begin(),heights.end());
        const int typical=heights[heights.size()/2],small=heights[heights.size()/5];
        const double scale=std::max({0.5,26.0/typical,20.0/small});
        if(typical>=43 && scale<0.85){
            scanw=std::max(1,int(std::lround(wh[0]*scale)));scanh=std::max(1,int(std::lround(wh[1]*scale)));
            Pix* reduced=pixScaleToSize(api.GetInputImage(),scanw,scanh);
            if(!reduced)return 5;
            api.SetImage(reduced);pixDestroy(&reduced);
            api.SetSourceResolution(int(std::lround(scale*300)));
        }
    }
    if(api.Recognize(nullptr)!=0)return 5;
    if(fwrite("RRW1",1,4,stdout)!=4)return 5;
    std::unique_ptr<tesseract::ResultIterator> it(api.GetIterator());
    std::vector<Word> words;uint32_t line=0;bool seen=false;
    if(it)do{
        if(it->Empty(tesseract::RIL_WORD))continue;
        std::unique_ptr<char[]> text(it->GetUTF8Text(tesseract::RIL_WORD));
        if(!text || !text[0] || strspn(text.get()," \t\r\n")==strlen(text.get()))continue;
        if(it->IsAtBeginningOf(tesseract::RIL_TEXTLINE) && seen)++line;
        seen=true;
        tesseract::Orientation orientation;tesseract::WritingDirection dir;tesseract::TextlineOrder order;float skew;
        it->Orientation(&orientation,&dir,&order,&skew);
        int x1,y1,x2,y2;
        // The writer places horizontal word boxes only. Refuse a known
        // rotated or substantially sloping text line instead of misplacing it.
        if(orientation!=tesseract::ORIENTATION_PAGE_UP || dir!=tesseract::WRITING_DIRECTION_LEFT_TO_RIGHT ||
           !std::isfinite(skew) || std::abs(skew)>0.0524f)return 6;
        if(it->Baseline(tesseract::RIL_TEXTLINE,&x1,&y1,&x2,&y2) &&
           (x2<=x1 || std::abs(y2-y1)>1+0.0524*(x2-x1)))return 6;
        // A Tesseract WORD box can cover most of an unspaced CJK line
        // because it uses linked input components. LSTM's *recognized*
        // symbols have their own boxes, including when one blob was split.
        tesseract::ResultIterator symbols(*it);x1=static_cast<int>(wh[0]);y1=static_cast<int>(wh[1]);x2=0;y2=0;
        do{
            int l,t,r,b;
            if(!symbols.BoundingBox(tesseract::RIL_SYMBOL,&l,&t,&r,&b))return 6;
            x1=std::min(x1,l);y1=std::min(y1,t);x2=std::max(x2,r);y2=std::max(y2,b);
            if(symbols.IsAtFinalElement(tesseract::RIL_WORD,tesseract::RIL_SYMBOL))break;
        }while(symbols.Next(tesseract::RIL_SYMBOL));
        if(x1<0 || y1<0 || x2<=x1 || y2<=y1 || x2>scanw || y2>scanh)return 6;
        x1=static_cast<int>(std::floor(double(x1)*wh[0]/scanw));y1=static_cast<int>(std::floor(double(y1)*wh[1]/scanh));
        x2=static_cast<int>(std::ceil(double(x2)*wh[0]/scanw));y2=static_cast<int>(std::ceil(double(y2)*wh[1]/scanh));
        size_t len=strlen(text.get());if(len>65536)return 5;
        words.push_back({line,x1,y1,x2,y2,std::string(text.get(),len)});
    }while(it->Next(tesseract::RIL_WORD));
    split_overlaps(words,page,wh[0]);
    for(auto& w:words){
        auto len=w.text.size();if(!word32(w.line)||!word32(w.l)||!word32(w.t)||!word32(w.r)||!word32(w.b)||
            !word32(static_cast<uint32_t>(len))||fwrite(w.text.data(),1,len,stdout)!=len)return 5;
    }
    return fflush(stdout)==0?0:5;
}
int main(int argc,char** argv){
    try{return recognize(argc,argv);}catch(const std::exception&){return 5;}
}
